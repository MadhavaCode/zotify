# A local song server for testing the audio player (examples/engine_probe.rs):
#   python3 -I tools/audio/song_server.py SONGS_DIR PORT
#   http://127.0.0.1:PORT/song?id=ID[&mode=norange|404|500][&cut=BYTES[&cuts=N]][&delay=MS][&rate=BYTES_PER_S]
# Serves SONGS_DIR/ID.mp3 with Range support (206), like Navidrome; can ignore ranges, fail,
# cut the connection after BYTES (the first N requests), wait before answering (a drive
# waking up) or trickle. Logs each request.
import http.server, os, sys, time, urllib.parse, threading
SONGS = sys.argv[1]; PORT = int(sys.argv[2])
cuts = {}  # (id) -> times cut so far (cut only the first N requests: &cuts=N)
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, *a): pass
    def do_GET(self):
        q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query); g = lambda k, d=None: q.get(k, [d])[0]
        sid = g('id'); mode = g('mode', ''); path = os.path.join(SONGS, sid + '.mp3')
        rng = self.headers.get('Range'); print(time.strftime('%H:%M:%S'), sid[:6], mode, rng, flush=True)
        if g('delay'): time.sleep(int(g('delay')) / 1000)
        if mode in ('404', '500') or not os.path.exists(path):
            self.send_response(int(mode) if mode in ('404', '500') else 404); self.send_header('Content-Length', '0'); self.end_headers(); return
        data = open(path, 'rb').read(); total = len(data); start = 0
        if rng and mode != 'norange':
            start = int(rng.split('=')[1].split('-')[0])
            self.send_response(206); self.send_header('Content-Range', f'bytes {start}-{total - 1}/{total}')
        else:
            self.send_response(200)
        self.send_header('Content-Length', str(total - start)); self.send_header('Content-Type', 'audio/mpeg'); self.end_headers()
        body = data[start:]
        cut = g('cut'); n_cuts = int(g('cuts', '1'))
        if cut and cuts.get(sid, 0) < n_cuts:
            cuts[sid] = cuts.get(sid, 0) + 1; body = body[:int(cut)]
        rate = g('rate')
        try:
            if rate:
                step = max(1, int(rate) // 20)
                for i in range(0, len(body), step): self.wfile.write(body[i:i + step]); time.sleep(0.05)
            else:
                self.wfile.write(body)
            if cut and len(body) < total - start: self.close_connection = True
        except (BrokenPipeError, ConnectionResetError): pass
http.server.ThreadingHTTPServer.daemon_threads = True
http.server.ThreadingHTTPServer(('127.0.0.1', PORT), H).serve_forever()
