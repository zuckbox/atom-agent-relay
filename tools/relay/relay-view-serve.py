#!/usr/bin/env python3
"""relay view --serve 처리기(RELAY-VIEW) — 127.0.0.1 전용, GET만, Host 검사, 무작위 경로 토큰, 엄격한 헤더.
사용: relay-view-serve.py <폴더> <포트> <경로 토큰> [준비 파일 — 바인드 성공 뒤 만든다]
- Host가 127.0.0.1:<포트> 나 localhost:<포트> 가 아니면 421(DNS rebinding 방어).
- 경로는 /<토큰>/… 만 열린다(그 밖은 404). 경로 탐색(..·절대 경로·심볼릭 링크 밖)은 404.
- 폴더 밖은 서빙하지 않는다. 쓰기 메서드는 405.
"""
import http.server
import os
import sys
import urllib.parse

ROOT = os.path.realpath(sys.argv[1])
PORT = int(sys.argv[2])
TOKEN = sys.argv[3]
READY = sys.argv[4] if len(sys.argv) > 4 else None
HOSTS = {f"127.0.0.1:{PORT}", f"localhost:{PORT}"}
CSP = ("default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; "
       "base-uri 'none'; form-action 'none'; frame-ancestors 'none'; object-src 'none'")
TYPES = {".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8"}


class H(http.server.BaseHTTPRequestHandler):
    server_version = "relay-view"
    sys_version = ""

    def log_message(self, *a):
        pass

    def _send(self, code, body=b"", ctype="text/plain; charset=utf-8"):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Content-Security-Policy", CSP)
        self.send_header("X-Frame-Options", "DENY")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def do_GET(self):
        if self.headers.get("Host", "") not in HOSTS:
            return self._send(421, b"misdirected")
        p = urllib.parse.urlsplit(self.path).path
        pre = "/" + TOKEN + "/"
        if not p.startswith(pre):
            return self._send(404, b"not found")
        rel = urllib.parse.unquote(p[len(pre):]) or "index.html"
        if "\x00" in rel:
            return self._send(404, b"not found")
        try:
            full = os.path.realpath(os.path.join(ROOT, rel))
        except (ValueError, OSError):
            return self._send(404, b"not found")
        if os.path.dirname(full) != ROOT or not os.path.isfile(full):   # 폴더 바로 아래 파일만
            return self._send(404, b"not found")
        ext = os.path.splitext(full)[1]
        if ext not in TYPES:
            return self._send(404, b"not found")
        with open(full, "rb") as f:
            self._send(200, f.read(), TYPES[ext])

    do_HEAD = do_GET

    def _no(self):
        self._send(405, b"read-only")

    do_POST = do_PUT = do_DELETE = do_PATCH = do_OPTIONS = _no


if __name__ == "__main__":
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), H)   # 바인드 실패면 여기서 예외로 끝난다
    if READY:
        open(READY, "w").close()                                     # 바인드 성공을 알린다(보기 주소 안내는 그 뒤)
    srv.serve_forever()
