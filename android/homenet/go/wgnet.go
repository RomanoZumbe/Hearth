// Package wgnet is an in-app WireGuard client for Android apps, bound with gomobile.
//
// It runs wireguard-go on a gVisor userspace network stack (tun/netstack): no VpnService, no
// VPN permission, no routes on the phone. Only connections the app hands to it go through the
// tunnel. The app reaches the netstack through a SOCKS5 proxy on 127.0.0.1 that requires a
// random per-tunnel username/password, so other apps on the phone cannot use it.
//
// Nothing in here is specific to an app: the Kotlin side (module :homenet) parses the wg-quick
// configuration, resolves the endpoint and decides what goes through the tunnel.
//
// Secrets (private and preshared keys) are passed in once and never logged.
package wgnet

import (
	"context"
	"crypto/ecdh"
	"crypto/rand"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"golang.zx2c4.com/wireguard/conn"
	"golang.zx2c4.com/wireguard/device"
	"golang.zx2c4.com/wireguard/tun/netstack"
)

// Tunnel is one running WireGuard interface with its SOCKS5 front door.
type Tunnel struct {
	dev      *device.Device
	tnet     *netstack.Net
	ln       net.Listener
	user     string
	pass     string
	rx, tx   atomic.Int64
	lastUse  atomic.Int64
	closed   atomic.Bool
	wg       sync.WaitGroup
	mu       sync.Mutex
	conns    map[net.Conn]struct{}
	dialTime time.Duration
}

// Logger receives short diagnostic lines (never secrets). Implemented in Kotlin.
type Logger interface {
	Log(line string)
}

var logger Logger

// SetLogger installs the diagnostic sink (nil = silent).
func SetLogger(l Logger) { logger = l }

func logf(format string, args ...any) {
	if l := logger; l != nil {
		l.Log(fmt.Sprintf(format, args...))
	}
}

// Start brings up a tunnel.
//
// uapi is the WireGuard UAPI configuration (private_key=…, public_key=…, endpoint=IP:port,
// allowed_ip=…; keys in hex), addresses and dns are comma-separated IP lists (interface address
// without prefix length; DNS servers reached through the tunnel), mtu 0 means 1280.
func Start(uapi, addresses, dns string, mtu int) (*Tunnel, error) {
	local, err := parseAddrs(addresses)
	if err != nil || len(local) == 0 {
		return nil, fmt.Errorf("interface address: %v", err)
	}
	dnsAddrs, err := parseAddrs(dns)
	if err != nil {
		return nil, fmt.Errorf("dns: %v", err)
	}
	if mtu <= 0 {
		mtu = 1280
	}
	tdev, tnet, err := netstack.CreateNetTUN(local, dnsAddrs, mtu)
	if err != nil {
		return nil, fmt.Errorf("netstack: %v", err)
	}
	dev := device.NewDevice(tdev, conn.NewDefaultBind(), &device.Logger{
		Verbosef: func(string, ...any) {},
		Errorf: func(format string, args ...any) {
			// wireguard-go error lines contain no key material.
			logf("wg: "+format, args...)
		},
	})
	if err := dev.IpcSet(uapi); err != nil {
		dev.Close()
		return nil, errors.New("invalid WireGuard configuration")
	}
	if err := dev.Up(); err != nil {
		dev.Close()
		return nil, fmt.Errorf("up: %v", err)
	}
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		dev.Close()
		return nil, fmt.Errorf("listen: %v", err)
	}
	t := &Tunnel{
		dev:      dev,
		tnet:     tnet,
		ln:       ln,
		user:     randomHex(8),
		pass:     randomHex(24),
		conns:    map[net.Conn]struct{}{},
		dialTime: 10 * time.Second,
	}
	t.touch()
	t.wg.Add(1)
	go t.serve()
	logf("tunnel up, proxy on %s", ln.Addr())
	return t, nil
}

// ProxyPort is the loopback port of the SOCKS5 proxy.
func (t *Tunnel) ProxyPort() int { return t.ln.Addr().(*net.TCPAddr).Port }

// ProxyUser and ProxyPassword are the SOCKS5 credentials (random per tunnel).
func (t *Tunnel) ProxyUser() string     { return t.user }
func (t *Tunnel) ProxyPassword() string { return t.pass }

// Resolve looks a name up through the tunnel's DNS servers; comma-separated IPs.
func (t *Tunnel) Resolve(host string, timeoutMs int) (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), time.Duration(timeoutMs)*time.Millisecond)
	defer cancel()
	addrs, err := t.tnet.LookupContextHost(ctx, host)
	if err != nil {
		return "", err
	}
	t.touch()
	return strings.Join(addrs, ","), nil
}

// SetEndpoint changes the peer endpoint (IP:port) after a network change or new DNS answer.
func (t *Tunnel) SetEndpoint(publicKeyHex, endpoint string) error {
	return t.dev.IpcSet(fmt.Sprintf("public_key=%s\nupdate_only=true\nendpoint=%s\n", publicKeyHex, endpoint))
}

// Rebind re-opens the UDP socket (the default network of the phone changed).
func (t *Tunnel) Rebind() error { return t.dev.BindUpdate() }

// LastHandshakeUnix is the time of the newest handshake (seconds, 0 = none yet).
func (t *Tunnel) LastHandshakeUnix() int64 {
	s, err := t.dev.IpcGet()
	if err != nil {
		return 0
	}
	var newest int64
	for _, line := range strings.Split(s, "\n") {
		if v, ok := strings.CutPrefix(line, "last_handshake_time_sec="); ok {
			var n int64
			fmt.Sscan(v, &n)
			if n > newest {
				newest = n
			}
		}
	}
	return newest
}

// RxBytes and TxBytes count payload bytes relayed through the proxy (both directions of the app).
func (t *Tunnel) RxBytes() int64 { return t.rx.Load() }
func (t *Tunnel) TxBytes() int64 { return t.tx.Load() }

// IdleMillis is the time since the last proxied byte, DNS answer or new connection.
func (t *Tunnel) IdleMillis() int64 { return time.Now().UnixMilli() - t.lastUse.Load() }

// OpenConnections is the number of proxied connections still open.
func (t *Tunnel) OpenConnections() int {
	t.mu.Lock()
	defer t.mu.Unlock()
	return len(t.conns)
}

// Close stops the proxy, closes all proxied connections and the WireGuard device.
func (t *Tunnel) Close() {
	if t.closed.Swap(true) {
		return
	}
	t.ln.Close()
	t.mu.Lock()
	for c := range t.conns {
		c.Close()
	}
	t.mu.Unlock()
	t.wg.Wait()
	t.dev.Close()
	logf("tunnel down")
}

func (t *Tunnel) touch() { t.lastUse.Store(time.Now().UnixMilli()) }

func (t *Tunnel) track(c net.Conn, add bool) {
	t.mu.Lock()
	if add {
		t.conns[c] = struct{}{}
	} else {
		delete(t.conns, c)
	}
	t.mu.Unlock()
}

func (t *Tunnel) serve() {
	defer t.wg.Done()
	for {
		c, err := t.ln.Accept()
		if err != nil {
			return
		}
		t.wg.Add(1)
		go func() {
			defer t.wg.Done()
			t.handle(c)
		}()
	}
}

// NewKeyPair makes a WireGuard key pair: "<private> <public>" in base64. The private key never
// leaves the device, only the public one goes to the pairing service.
func NewKeyPair() (string, error) {
	k, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		return "", err
	}
	b := k.Bytes()
	// Clamped as `wg genkey` writes it.
	b[0] &= 248
	b[31] = b[31]&127 | 64
	enc := base64.StdEncoding.EncodeToString
	return enc(b) + " " + enc(k.PublicKey().Bytes()), nil
}

func parseAddrs(s string) ([]netip.Addr, error) {
	var out []netip.Addr
	for _, p := range strings.Split(s, ",") {
		p = strings.TrimSpace(p)
		if p == "" {
			continue
		}
		a, err := netip.ParseAddr(p)
		if err != nil {
			return nil, err
		}
		out = append(out, a)
	}
	return out, nil
}

func randomHex(n int) string {
	b := make([]byte, n)
	if _, err := rand.Read(b); err != nil {
		panic(err)
	}
	return hex.EncodeToString(b)
}
