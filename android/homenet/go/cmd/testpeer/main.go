// testpeer runs a userspace WireGuard peer for emulator tests (no root): it plays the home
// router, prints the client configuration to import into the app, and forwards TCP ports of its
// tunnel address to the host (the fake app server).
//
//	go run ./cmd/testpeer -port 51999 -endpoint 10.0.2.2 -forward 8080=127.0.0.1:28911 -conf peer.conf
//
// The emulator reaches the host as 10.0.2.2. The printed configuration contains a throwaway key
// pair made at start; it is useless once the peer stops.
package main

import (
	"flag"
	"fmt"
	"log"
	"net/netip"
	"os"
	"os/signal"
	"strings"
	"syscall"

	"de.romanozumbe/homenet/testpeer"
)

func main() {
	port := flag.Int("port", 51999, "UDP port on the host")
	endpoint := flag.String("endpoint", "10.0.2.2", "host name/IP the client uses as Endpoint")
	addr := flag.String("addr", "10.99.0.1", "peer address inside the tunnel")
	client := flag.String("client", "10.99.0.2", "client address inside the tunnel")
	allowed := flag.String("allowed", "10.99.0.0/24", "AllowedIPs written into the client configuration")
	extra := flag.String("extra", "", "further addresses of the peer's netstack, comma-separated (e.g. 10.0.2.2)")
	conf := flag.String("conf", "", "write the client configuration to this file (else stdout)")
	var forwards multi
	flag.Var(&forwards, "forward", "[tunnelIP:]port=host:port (repeatable)")
	blob := flag.Int("blob", 0, "serve GET /blob?mb=N (random bytes) on this tunnel port for throughput tests")
	flag.Parse()

	var extras []string
	if *extra != "" {
		extras = strings.Split(*extra, ",")
	}
	p, err := testpeer.Start(*port, *addr, *client, extras...)
	if err != nil {
		log.Fatal(err)
	}
	defer p.Close()
	for _, f := range forwards {
		listen, host, ok := strings.Cut(f, "=")
		if !strings.Contains(listen, ":") {
			listen = *addr + ":" + listen
		}
		ap, err := netip.ParseAddrPort(listen)
		if !ok || err != nil {
			log.Fatalf("bad -forward %q", f)
		}
		if err := p.Forward(ap, host); err != nil {
			log.Fatal(err)
		}
		log.Printf("forward %s -> %s", ap, host)
	}
	if *blob > 0 {
		if err := p.ServeBlob(*blob); err != nil {
			log.Fatal(err)
		}
		log.Printf("blob server on %s:%d", *addr, *blob)
	}
	c := p.ClientConf(*endpoint, *allowed)
	if *conf != "" {
		if err := os.WriteFile(*conf, []byte(c), 0o600); err != nil {
			log.Fatal(err)
		}
		log.Printf("client configuration written to %s", *conf)
	} else {
		fmt.Print(c)
	}
	log.Printf("WireGuard test peer on udp/%d", p.Port)
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, os.Interrupt, syscall.SIGTERM)
	<-sig
}

type multi []string

func (m *multi) String() string     { return strings.Join(*m, ",") }
func (m *multi) Set(v string) error { *m = append(*m, v); return nil }
