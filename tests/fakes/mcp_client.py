"""A scripted MCP client (Streamable HTTP, JSON answers) for the tests: initialize, requests,
notifications and tool calls against Hearth's AI tools plugin. Nothing here calls an AI."""
import json
import urllib.error
import urllib.request

PROTOCOL = "2025-06-18"


class McpClient:
    def __init__(self, url, token=None, name="Test Client"):
        self.url, self.token, self.name = url, token, name
        self.session = None
        self.next_id = 0

    def post(self, body, raw=None, method="POST"):
        """POST a message; returns (status, headers, parsed body or None)."""
        h = {"content-type": "application/json", "accept": "application/json, text/event-stream"}
        if self.token:
            h["authorization"] = f"Bearer {self.token}"
        if self.session:
            h["mcp-session-id"] = self.session
        data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
        r = urllib.request.Request(self.url, data=data, method=method, headers=h)
        try:
            res = urllib.request.urlopen(r, timeout=20)
            status, headers, t = res.status, res.headers, res.read()
        except urllib.error.HTTPError as e:
            status, headers, t = e.code, e.headers, e.read()
        try:
            parsed = json.loads(t) if t else None
        except ValueError:
            parsed = t.decode(errors="replace")
        return status, headers, parsed

    def request(self, method, params=None):
        self.next_id += 1
        msg = {"jsonrpc": "2.0", "id": self.next_id, "method": method}
        if params is not None:
            msg["params"] = params
        return self.post(msg)

    def notify(self, method, params=None):
        msg = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            msg["params"] = params
        return self.post(msg)

    def initialize(self, version=PROTOCOL):
        status, headers, body = self.request("initialize", {"protocolVersion": version, "capabilities": {}, "clientInfo": {"name": self.name, "version": "1.0"}})
        if headers is not None and headers.get("mcp-session-id"):
            self.session = headers.get("mcp-session-id")
        self.notify("notifications/initialized")
        return status, headers, body

    def tool(self, name, args=None):
        """Call a tool: returns its result object (content, structuredContent, isError)."""
        status, _, body = self.request("tools/call", {"name": name, "arguments": args or {}})
        if not isinstance(body, dict) or "result" not in body:
            return {"isError": True, "http": status, "body": body}
        return body["result"]
