"""Fake FreeIPA directory for the `ipa` suite (plan/freeipa-login.md): plain LDAP (the LDAPS path
is covered by the unit tests), FreeIPA's layout (uid=<uid>,cn=users,cn=accounts,dc=home,dc=lan)
and its access rule that anonymous searches don't see memberOf. Hearth's own Kerberos bind is
the fake GSSAPI of src/ipa/gss.rs (FAKE-GSS:<principal>, WRAP:<data>).

argv: users file (JSON {"users": {uid: {"password", "groups", "locked"}}}, read on every request,
so the test can change people while Hearth runs), port (default 18389). Appends each bind to
<users file>.binds (one line: "simple <uid>" or "gssapi <principal>")."""
import json, socketserver, sys

FILE = sys.argv[1]
PORT = int(sys.argv[2]) if len(sys.argv) > 2 else 18389
BASE = "dc=home,dc=lan"
USERS = f"cn=users,cn=accounts,{BASE}"


def users():
    with open(FILE) as f:
        return json.load(f)["users"]


def note(line):
    with open(FILE + ".binds", "a") as f:
        f.write(line + "\n")


def blen(n):
    if n < 0x80:
        return bytes([n])
    b = n.to_bytes((n.bit_length() + 7) // 8, "big")
    return bytes([0x80 | len(b)]) + b


def tlv(tag, body):
    return bytes([tag]) + blen(len(body)) + body


def integer(tag, n):
    return tlv(tag, n.to_bytes(max(1, (n.bit_length() + 8) // 8), "big", signed=True))


def octets(s):
    return tlv(0x04, s if isinstance(s, bytes) else s.encode())


def parse(buf):
    """[(tag, body)] of the elements in buf."""
    out, i = [], 0
    while i < len(buf):
        tag, l = buf[i], buf[i + 1]
        i += 2
        if l & 0x80:
            n = l & 0x7F
            l = int.from_bytes(buf[i:i + n], "big")
            i += n
        out.append((tag, buf[i:i + l]))
        i += l
    return out


def result(tag, code, msg="", sasl=None):
    body = integer(0x0A, code) + octets(b"") + octets(msg)
    if sasl is not None:
        body += tlv(0x87, sasl)
    return tlv(tag, body)


class Handler(socketserver.BaseRequestHandler):
    def read_msg(self):
        head = self.recv_exact(2)
        if not head:
            return None
        l = head[1]
        if l & 0x80:
            lb = self.recv_exact(l & 0x7F)
            l = int.from_bytes(lb, "big")
        return self.recv_exact(l)

    def recv_exact(self, n):
        b = b""
        while len(b) < n:
            c = self.request.recv(n - len(b))
            if not c:
                return None
            b += c
        return b

    def send(self, mid, op):
        self.request.sendall(tlv(0x30, integer(0x02, mid) + op))

    def handle(self):
        bound, step, who = None, 0, ""
        while True:
            body = self.read_msg()
            if body is None:
                return
            (_, mid), (tag, op) = parse(body)[:2]
            mid = int.from_bytes(mid, "big")
            if tag == 0x42:
                return
            if tag == 0x60:
                parts = parse(op)
                dn, (atag, auth) = parts[1][1].decode(), parts[2]
                if atag == 0x80:
                    pw = auth.decode()
                    uid = dn[4:-len("," + USERS)] if dn.startswith("uid=") and dn.endswith("," + USERS) else ""
                    u = users().get(uid)
                    if not pw:
                        code, msg = 0, ""
                    elif u and u["password"] == pw and u.get("locked"):
                        code, msg = 53, "Account inactivated. Contact system administrator."
                    elif u and u["password"] == pw:
                        code, msg = 0, ""
                    else:
                        code, msg = 49, ""
                    bound = uid if code == 0 and pw else None
                    note(f"simple {uid} {code}")
                    self.send(mid, result(0x61, code, msg))
                else:
                    sp = parse(auth)
                    creds = sp[1][1] if len(sp) > 1 else b""
                    if step == 0 and creds.startswith(b"FAKE-GSS:"):
                        who, step = creds[9:].decode(), 1
                        self.send(mid, result(0x61, 14, sasl=b"FAKE-AP-REP"))
                    elif step == 1:
                        step = 2
                        self.send(mid, result(0x61, 14, sasl=b"WRAP:\x07\x00\x10\x00"))
                    elif step == 2 and creds.startswith(b"WRAP:\x01"):
                        step, bound = 0, who
                        note(f"gssapi {who}")
                        self.send(mid, result(0x61, 0))
                    else:
                        step = 0
                        self.send(mid, result(0x61, 49))
            elif tag == 0x63:
                parts = parse(op)
                base = parts[0][1].decode()
                f = parse(parts[6][1])
                attr, value = f[0][1].decode(), f[1][1].decode()
                u = users().get(value) if base == USERS and attr == "uid" else None
                if u is not None:
                    attrs = tlv(0x30, octets("uid") + tlv(0x31, octets(value)))
                    if bound:
                        groups = b"".join(octets(f"cn={g},cn=groups,cn=accounts,{BASE}") for g in u.get("groups", []))
                        attrs += tlv(0x30, octets("memberOf") + tlv(0x31, groups))
                        if u.get("locked"):
                            attrs += tlv(0x30, octets("nsAccountLock") + tlv(0x31, octets("TRUE")))
                    self.send(mid, tlv(0x64, octets(f"uid={value},{USERS}") + tlv(0x30, attrs)))
                self.send(mid, result(0x65, 0))
            else:
                self.send(mid, result(0x61, 2, "unsupported"))


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


if __name__ == "__main__":
    Server(("127.0.0.1", PORT), Handler).serve_forever()
