import os
import ssl
import subprocess
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit


class Forge(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def serve(self):
        url = urlsplit(self.path)
        if "Authorization" not in self.headers and not url.path.startswith("/team/public.git/"):
            self.send_error(404)
            return
        env = dict(os.environ, REQUEST_METHOD=self.command, PATH_INFO=url.path,
                   QUERY_STRING=url.query, GIT_PROJECT_ROOT=os.getcwd(),
                   GIT_HTTP_EXPORT_ALL="1", HTTP_GIT_PROTOCOL=self.headers.get("Git-Protocol", ""),
                   CONTENT_TYPE=self.headers.get("Content-Type", ""))
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        response = subprocess.check_output(["git", "http-backend"], env=env, input=body)
        self.send_response(200)
        _, data = response.split(b"\r\n\r\n", 1)
        self.send_header("Content-Length", str(len(data)))
        self.flush_headers()
        self.wfile.write(response)

    do_GET = do_POST = serve


server = ThreadingHTTPServer(("127.0.0.1", 0), Forge)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain("cert.pem", "key.pem")
server.socket = context.wrap_socket(server.socket, server_side=True)
print(server.server_port, flush=True)
server.serve_forever()
