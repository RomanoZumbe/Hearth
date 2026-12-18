// Package testpeer is a WireGuard peer on a userspace network stack for tests: it plays the
// home router (the FRITZ!Box) without root, kernel modules or a real network. Behind it, TCP
// ports of its netstack address can be forwarded to ports on the host (a fake app server).
package testpeer

import (
	"context"
	"crypto/rand"
	"encoding/base64"
	"encoding/hex"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/netip"
	"strconv"
	"sync"

	"golang.org/x/crypto/curve25519"
	"golang.zx2c4.com/wireguard/conn"
	"golang.zx2c4.com/wireguard/device"
	"golang.zx2c4.com/wireguard/tun/netstack"
)

// Key is a Curve25519 key pair.
type Key struct{ Private, Public [32]byte }

// NewKey makes a fresh key pair.
func NewKey() Key {
	var k Key
	if _, err := rand.Read(k.Private[:]); err != nil {
		panic(err)
	}
	k.Private[0] &= 248
	k.Private[31] = (k.Private[31] & 127) | 64
	pub, err := curve25519.X25519(k.Private[:], curve25519.Basepoint)
	if err != nil {
		panic(err)
	}
	copy(k.Public[:], pub)
	return k
}

func (k Key) PrivateB64() string { return base64.StdEncoding.EncodeToString(k.Private[:]) }
func (k Key) PublicB64() string  { return base64.StdEncoding.EncodeToString(k.Public[:]) }
func (k Key) PrivateHex() string { return hex.EncodeToString(k.Private[:]) }
func (k Key) PublicHex() string  { return hex.EncodeToString(k.Public[:]) }

// Peer is the "router" side.
type Peer struct {
	Key      Key
	Client   Key
	PSK      [32]byte
	Addr     netip.Addr // the peer's own address in the tunnel network (e.g. 10.99.0.1)
	ClientIP netip.Addr // the client's address (e.g. 10.99.0.2)
	Net      *netstack.Net
	Port     int // UDP port on the host
	dev      *device.Device
	lns      []net.Listener
	mu       sync.Mutex
}

// Start listens for WireGuard on UDP 0.0.0.0:port (0 = any free port). extra are further
// addresses the peer's netstack owns (e.g. a LAN address the server has at "home").
func Start(port int, addr, clientIP string, extra ...string) (*Peer, error) {
	p := &Peer{Key: NewKey(), Client: NewKey(), Addr: netip.MustParseAddr(addr), ClientIP: netip.MustParseAddr(clientIP)}
	if _, err := rand.Read(p.PSK[:]); err != nil {
		return nil, err
	}
	if port == 0 {
		l, err := net.ListenUDP("udp", &net.UDPAddr{})
		if err != nil {
			return nil, err
		}
		port = l.LocalAddr().(*net.UDPAddr).Port
		l.Close()
	}
	p.Port = port
	addrs := []netip.Addr{p.Addr}
	for _, e := range extra {
		addrs = append(addrs, netip.MustParseAddr(e))
	}
	tdev, tnet, err := netstack.CreateNetTUN(addrs, nil, 1420)
	if err != nil {
		return nil, err
	}
	p.Net = tnet
	p.dev = device.NewDevice(tdev, conn.NewDefaultBind(), device.NewLogger(device.LogLevelError, "peer: "))
	cfg := fmt.Sprintf("private_key=%s\nlisten_port=%d\npublic_key=%s\npreshared_key=%s\nallowed_ip=%s/32\n",
		p.Key.PrivateHex(), port, p.Client.PublicHex(), hex.EncodeToString(p.PSK[:]), p.ClientIP)
	if err := p.dev.IpcSet(cfg); err != nil {
		return nil, err
	}
	if err := p.dev.Up(); err != nil {
		return nil, err
	}
	return p, nil
}

// ClientConf is the wg-quick configuration the client imports (like the FRITZ!Box QR code).
func (p *Peer) ClientConf(endpointHost string, allowed string) string {
	return fmt.Sprintf(`[Interface]
PrivateKey = %s
Address = %s/24
DNS = %s

[Peer]
PublicKey = %s
PresharedKey = %s
AllowedIPs = %s
Endpoint = %s
PersistentKeepalive = 25
`, p.Client.PrivateB64(), p.ClientIP, p.Addr, p.Key.PublicB64(), base64.StdEncoding.EncodeToString(p.PSK[:]),
		allowed, net.JoinHostPort(endpointHost, strconv.Itoa(p.Port)))
}

// Forward accepts TCP on listen (an address of the peer's netstack) and connects each
// connection to hostAddr on the host (e.g. 127.0.0.1:8080).
func (p *Peer) Forward(listen netip.AddrPort, hostAddr string) error {
	ln, err := p.Net.ListenTCPAddrPort(listen)
	if err != nil {
		return err
	}
	p.mu.Lock()
	p.lns = append(p.lns, ln)
	p.mu.Unlock()
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			go func() {
				defer c.Close()
				up, err := (&net.Dialer{}).DialContext(context.Background(), "tcp", hostAddr)
				if err != nil {
					return
				}
				defer up.Close()
				done := make(chan struct{}, 2)
				go func() { io.Copy(up, c); done <- struct{}{} }()
				go func() { io.Copy(c, up); done <- struct{}{} }()
				<-done
			}()
		}
	}()
	return nil
}

// Close stops everything.
func (p *Peer) Close() {
	p.mu.Lock()
	for _, l := range p.lns {
		l.Close()
	}
	p.mu.Unlock()
	p.dev.Close()
}

// ServeBlob serves GET /blob?mb=N (N MiB of pseudo-random bytes) on tunnelPort for throughput
// tests, and GET /api/v1/info with a fixed server id for reachability tests.
func (p *Peer) ServeBlob(tunnelPort int) error {
	ln, err := p.Net.ListenTCP(&net.TCPAddr{IP: p.Addr.AsSlice(), Port: tunnelPort})
	if err != nil {
		return err
	}
	p.mu.Lock()
	p.lns = append(p.lns, ln)
	p.mu.Unlock()
	go func() { _ = http.Serve(ln, BlobHandler()) }()
	return nil
}

// BlobHandler is the HTTP handler of ServeBlob.
func BlobHandler() http.Handler {
	chunk := make([]byte, 1<<20)
	_, _ = rand.Read(chunk)
	mux := http.NewServeMux()
	mux.HandleFunc("/blob", func(w http.ResponseWriter, r *http.Request) {
		mb, _ := strconv.Atoi(r.URL.Query().Get("mb"))
		if mb <= 0 {
			mb = 1
		}
		w.Header().Set("Content-Type", "application/octet-stream")
		w.Header().Set("Content-Length", strconv.Itoa(mb<<20))
		for i := 0; i < mb; i++ {
			if _, err := w.Write(chunk); err != nil {
				return
			}
		}
	})
	mux.HandleFunc("/api/v1/info", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = io.WriteString(w, `{"server_id":"test-peer-server","name":"Testpeer","version":"0","api_version":1}`)
	})
	return mux
}
