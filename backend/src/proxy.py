import asyncio
import json
import sys
from pathlib import Path
from mitmproxy import http, options
from mitmproxy.tools.dump import DumpMaster


registries = {
    "registry.npmjs.org", "registry.yarnpkg.com", "pypi.org",
    "files.pythonhosted.org", "index.crates.io", "static.crates.io",
    "crates.io", "proxy.golang.org", "sum.golang.org",
    "dl-cdn.alpinelinux.org", "deb.debian.org", "security.debian.org",
    "archive.ubuntu.com", "ports.ubuntu.com", "security.ubuntu.com",
    "repo.maven.apache.org", "repo1.maven.org", "rubygems.org",
}


class Gateway:
    def __init__(self, config):
        self.hosts = set(config["hosts"])
        self.open = config["network"] == "open"
        if config["network"] == "packages":
            self.hosts.update(registries)
        self.headers = config["headers"]

    def running(self):
        print(json.dumps(Path("/tmp/ca/mitmproxy-ca-cert.pem").read_text()), flush=True)

    def allowed(self, host, port):
        return self.open or (host.lower() in self.hosts and port in (80, 443))

    def server_connect(self, data):
        if not self.allowed(*data.server.address):
            data.server.error = "Destination denied"

    def http_connect(self, flow):
        if not self.allowed(flow.request.host, flow.request.port):
            flow.response = http.Response.make(403, b"Destination denied")

    def requestheaders(self, flow):
        req = flow.request
        host = req.host.lower()
        if not self.allowed(host, req.port):
            flow.response = http.Response.make(403, b"Destination denied")
            return
        if req.scheme != "https" or req.port != 443 or not flow.client_conn.tls:
            return
        if (flow.client_conn.sni or "").lower() != host or flow.server_conn.address != (host, 443):
            flow.response = http.Response.make(403, b"TLS authority mismatch")
            return
        for header in self.headers:
            if host == header["host"]:
                req.headers[header["key"]] = header["value"]


async def main():
    config = json.loads(sys.stdin.readline())
    opts = options.Options(confdir="/tmp/ca", listen_host=config["address"],
                           rawtcp=False, upstream_cert=False, http2=False)
    master = DumpMaster(opts, with_termlog=False, with_dumper=False)
    opts.update(connection_strategy="lazy", block_global=False)
    master.addons.add(Gateway(config))
    await master.run()


asyncio.run(main())
