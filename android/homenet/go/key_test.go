package wgnet

import (
	"crypto/ecdh"
	"encoding/base64"
	"strings"
	"testing"
)

func TestNewKeyPairMatches(t *testing.T) {
	s, err := NewKeyPair()
	if err != nil {
		t.Fatal(err)
	}
	priv, pub, _ := strings.Cut(s, " ")
	b, _ := base64.StdEncoding.DecodeString(priv)
	k, err := ecdh.X25519().NewPrivateKey(b)
	if err != nil {
		t.Fatal(err)
	}
	if base64.StdEncoding.EncodeToString(k.PublicKey().Bytes()) != pub {
		t.Fatal("the public key does not belong to the private one")
	}
}
