package wgnet

import (
	"context"
	"crypto/subtle"
	"encoding/binary"
	"errors"
	"io"
	"net"
	"net/netip"
	"strconv"
	"time"
)

// Minimal SOCKS5 server (RFC 1928 CONNECT, RFC 1929 username/password) whose outgoing side is
// the WireGuard netstack. Only CONNECT; no BIND, no UDP ASSOCIATE.

const (
	socksVersion   = 5
	methodUserPass = 2
	methodNone     = 0xff
	cmdConnect     = 1
	atypIPv4       = 1
	atypDomain     = 3
	atypIPv6       = 4
)

func (t *Tunnel) handle(c net.Conn) {
	defer c.Close()
	t.track(c, true)
	defer t.track(c, false)
	_ = c.SetDeadline(time.Now().Add(t.dialTime + 5*time.Second))
	target, err := t.handshake(c)
	if err != nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), t.dialTime)
	up, err := t.tnet.DialContext(ctx, "tcp", target)
	cancel()
	if err != nil {
		logf("connect %s through the tunnel failed: %v", target, err)
		reply(c, 5) // connection refused / unreachable
		return
	}
	defer up.Close()
	t.track(up, true)
	defer t.track(up, false)
	if err := reply(c, 0); err != nil {
		return
	}
	_ = c.SetDeadline(time.Time{})
	t.touch()
	done := make(chan struct{}, 2)
	go func() {
		t.pipe(up, c, &t.tx)
		closeWrite(up)
		done <- struct{}{}
	}()
	go func() {
		t.pipe(c, up, &t.rx)
		closeWrite(c)
		done <- struct{}{}
	}()
	<-done
	<-done
}

type counter interface{ Add(int64) int64 }

func (t *Tunnel) pipe(dst io.Writer, src io.Reader, n counter) {
	buf := make([]byte, 64*1024)
	for {
		r, err := src.Read(buf)
		if r > 0 {
			if _, werr := dst.Write(buf[:r]); werr != nil {
				return
			}
			n.Add(int64(r))
			t.touch()
		}
		if err != nil {
			return
		}
	}
}

func closeWrite(c net.Conn) {
	if cw, ok := c.(interface{ CloseWrite() error }); ok {
		_ = cw.CloseWrite()
	}
}

func (t *Tunnel) handshake(c net.Conn) (string, error) {
	var h [2]byte
	if _, err := io.ReadFull(c, h[:]); err != nil || h[0] != socksVersion {
		return "", errors.New("not socks5")
	}
	methods := make([]byte, h[1])
	if _, err := io.ReadFull(c, methods); err != nil {
		return "", err
	}
	ok := false
	for _, m := range methods {
		if m == methodUserPass {
			ok = true
		}
	}
	if !ok {
		c.Write([]byte{socksVersion, methodNone})
		return "", errors.New("no acceptable method")
	}
	if _, err := c.Write([]byte{socksVersion, methodUserPass}); err != nil {
		return "", err
	}
	// RFC 1929
	var v [2]byte
	if _, err := io.ReadFull(c, v[:]); err != nil || v[0] != 1 {
		return "", errors.New("bad auth version")
	}
	user := make([]byte, v[1])
	if _, err := io.ReadFull(c, user); err != nil {
		return "", err
	}
	var pl [1]byte
	if _, err := io.ReadFull(c, pl[:]); err != nil {
		return "", err
	}
	pass := make([]byte, pl[0])
	if _, err := io.ReadFull(c, pass); err != nil {
		return "", err
	}
	userOK := subtle.ConstantTimeCompare(user, []byte(t.user)) == 1
	passOK := subtle.ConstantTimeCompare(pass, []byte(t.pass)) == 1
	if !userOK || !passOK {
		c.Write([]byte{1, 1})
		return "", errors.New("auth failed")
	}
	if _, err := c.Write([]byte{1, 0}); err != nil {
		return "", err
	}
	var req [4]byte
	if _, err := io.ReadFull(c, req[:]); err != nil || req[0] != socksVersion {
		return "", errors.New("bad request")
	}
	if req[1] != cmdConnect {
		reply(c, 7)
		return "", errors.New("command not supported")
	}
	var host string
	switch req[3] {
	case atypIPv4:
		var a [4]byte
		if _, err := io.ReadFull(c, a[:]); err != nil {
			return "", err
		}
		host = netip.AddrFrom4(a).String()
	case atypIPv6:
		var a [16]byte
		if _, err := io.ReadFull(c, a[:]); err != nil {
			return "", err
		}
		host = netip.AddrFrom16(a).String()
	case atypDomain:
		var l [1]byte
		if _, err := io.ReadFull(c, l[:]); err != nil {
			return "", err
		}
		d := make([]byte, l[0])
		if _, err := io.ReadFull(c, d); err != nil {
			return "", err
		}
		host = string(d)
	default:
		reply(c, 8)
		return "", errors.New("address type not supported")
	}
	var p [2]byte
	if _, err := io.ReadFull(c, p[:]); err != nil {
		return "", err
	}
	return net.JoinHostPort(host, strconv.Itoa(int(binary.BigEndian.Uint16(p[:])))), nil
}

func reply(c net.Conn, code byte) error {
	_, err := c.Write([]byte{socksVersion, code, 0, atypIPv4, 0, 0, 0, 0, 0, 0})
	return err
}
