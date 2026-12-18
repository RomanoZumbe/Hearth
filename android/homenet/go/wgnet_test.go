package wgnet

import (
	"bufio"
	"encoding/base64"
	"encoding/hex"
	"fmt"
	"io"
	"net"
	"net/http"
	"strconv"
	"strings"
	"testing"
	"time"

	"de.romanozumbe/homenet/testpeer"
)

func startPair(t *testing.T) (*testpeer.Peer, *Tunnel) {
	t.Helper()
	p, err := testpeer.Start(0, "10.99.0.1", "10.99.0.2")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	if err := p.ServeBlob(80); err != nil {
		t.Fatal(err)
	}
	uapi := fmt.Sprintf("private_key=%s\npublic_key=%s\npreshared_key=%s\nendpoint=127.0.0.1:%d\nallowed_ip=10.99.0.0/24\npersistent_keepalive_interval=25\n",
		p.Client.PrivateHex(), p.Key.PublicHex(), hex.EncodeToString(p.PSK[:]), p.Port)
	tun, err := Start(uapi, "10.99.0.2", "10.99.0.1", 1420)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(tun.Close)
	return p, tun
}

// socksDial does the client side of the SOCKS5 handshake like the Kotlin SocketFactory.
func socksDial(t *testing.T, tun *Tunnel, user, pass, host string, port int) (net.Conn, byte) {
	t.Helper()
	c, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", tun.ProxyPort()))
	if err != nil {
		t.Fatal(err)
	}
	c.SetDeadline(time.Now().Add(20 * time.Second))
	c.Write([]byte{5, 1, 2})
	var m [2]byte
	io.ReadFull(c, m[:])
	if m[1] != 2 {
		t.Fatalf("method %v", m)
	}
	auth := []byte{1, byte(len(user))}
	auth = append(auth, user...)
	auth = append(auth, byte(len(pass)))
	auth = append(auth, pass...)
	c.Write(auth)
	var a [2]byte
	io.ReadFull(c, a[:])
	if a[1] != 0 {
		c.Close()
		return nil, 0xff
	}
	ip := net.ParseIP(host).To4()
	req := []byte{5, 1, 0, 1}
	req = append(req, ip...)
	req = append(req, byte(port>>8), byte(port))
	c.Write(req)
	var r [10]byte
	if _, err := io.ReadFull(c, r[:]); err != nil {
		t.Fatal(err)
	}
	if r[1] != 0 {
		c.Close()
		return nil, r[1]
	}
	c.SetDeadline(time.Time{})
	return c, 0
}

func TestProxyThroughTunnel(t *testing.T) {
	_, tun := startPair(t)
	c, code := socksDial(t, tun, tun.ProxyUser(), tun.ProxyPassword(), "10.99.0.1", 80)
	if code != 0 {
		t.Fatalf("connect failed: %d", code)
	}
	defer c.Close()
	fmt.Fprintf(c, "GET /api/v1/info HTTP/1.1\r\nHost: 10.99.0.1\r\nConnection: close\r\n\r\n")
	resp, err := http.ReadResponse(bufio.NewReader(c), nil)
	if err != nil {
		t.Fatal(err)
	}
	body, _ := io.ReadAll(resp.Body)
	if !strings.Contains(string(body), "test-peer-server") {
		t.Fatalf("body %q", body)
	}
	if tun.LastHandshakeUnix() == 0 {
		t.Fatal("no handshake")
	}
	if tun.RxBytes() == 0 || tun.TxBytes() == 0 {
		t.Fatal("no counters")
	}
}

func TestWrongPasswordRejected(t *testing.T) {
	_, tun := startPair(t)
	c, code := socksDial(t, tun, tun.ProxyUser(), "wrong", "10.99.0.1", 80)
	if c != nil || code != 0xff {
		t.Fatal("wrong password accepted")
	}
}

func TestUnreachableTargetFails(t *testing.T) {
	_, tun := startPair(t)
	tun.dialTime = 2 * time.Second
	_, code := socksDial(t, tun, tun.ProxyUser(), tun.ProxyPassword(), "10.99.0.1", 81)
	if code == 0 {
		t.Fatal("closed port connected")
	}
}

func TestCloseIsIdempotent(t *testing.T) {
	_, tun := startPair(t)
	tun.Close()
	tun.Close()
	if _, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", tun.ProxyPort())); err == nil {
		t.Fatal("proxy still listening")
	}
}

func TestInvalidConfig(t *testing.T) {
	if _, err := Start("private_key=zz\n", "10.0.0.2", "", 0); err == nil {
		t.Fatal("accepted")
	}
	if _, err := Start("", "", "", 0); err == nil {
		t.Fatal("accepted without address")
	}
}

// TestThroughput measures the data path (host loopback, both ends userspace): an upper bound
// for what the phone can do; logged for docs/status.
func TestThroughput(t *testing.T) {
	_, tun := startPair(t)
	c, code := socksDial(t, tun, tun.ProxyUser(), tun.ProxyPassword(), "10.99.0.1", 80)
	if code != 0 {
		t.Fatal(code)
	}
	defer c.Close()
	const mb = 64
	start := time.Now()
	fmt.Fprintf(c, "GET /blob?mb=%d HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n", mb)
	resp, err := http.ReadResponse(bufio.NewReader(c), nil)
	if err != nil {
		t.Fatal(err)
	}
	n, _ := io.Copy(io.Discard, resp.Body)
	d := time.Since(start)
	if n != mb<<20 {
		t.Fatalf("got %d bytes", n)
	}
	t.Logf("throughput: %d MiB in %v = %.0f Mbit/s", mb, d, float64(n*8)/d.Seconds()/1e6)
}

func TestClientConfRoundTrip(t *testing.T) {
	p, err := testpeer.Start(0, "10.99.0.1", "10.99.0.2")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	conf := p.ClientConf("example.invalid", "10.99.0.0/24")
	if !strings.Contains(conf, "Endpoint = example.invalid:"+strconv.Itoa(p.Port)) {
		t.Fatal(conf)
	}
	if _, err := base64.StdEncoding.DecodeString(p.Client.PrivateB64()); err != nil {
		t.Fatal(err)
	}
}
