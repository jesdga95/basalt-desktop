"""Linux loopback browser comparison. Supply one installed executable per run."""
import argparse
from contextlib import suppress
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
from queue import Queue
import signal
from statistics import median
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
from time import monotonic

PAGE = b"""<!doctype html><title>Local browser benchmark</title>
<button id="go">Start</button><script>
const button = document.getElementById("go");
button.onclick = () => button.textContent += ".";
requestAnimationFrame(async () => {
  await fetch('/ready');
  const times = [];
  for (let i=0; i<120; ++i) {
    const start = performance.now();
    button.click();
    await new Promise(resolve => requestAnimationFrame(resolve));
    times.push(performance.now()-start);
  }
  await fetch('/done', {method:'POST',body:JSON.stringify(times)});
});
</script>"""


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path == '/ready':
            self.server.results.put(monotonic())
        self.send_response(200)
        self.send_header('Content-Type', 'text/html')
        self.end_headers()
        if self.path == '/':
            self.wfile.write(PAGE)

    def do_POST(self):
        size = int(self.headers.get('content-length', '0'))
        if self.path != '/done' or not 0 < size < 16384:
            return self.send_error(400)
        self.server.results.put(json.loads(self.rfile.read(size)))
        self.send_response(204)
        self.end_headers()


def resources(group):
    rss = ticks = 0
    pids = set()
    for p in Path('/proc').glob('[0-9]*'):
        with suppress(OSError, ValueError, IndexError):
            stat = (p/'stat').read_text().rsplit(')', 1)[1].split()
            if int(stat[2]) == group:
                pids.add(int(p.name))
                ticks += int(stat[11]) + int(stat[12])
                rss += int(stat[21]) * os.sysconf('SC_PAGE_SIZE')
    vram = None
    with suppress(OSError, subprocess.SubprocessError):
        lines = subprocess.check_output(['nvidia-smi', 'pmon', '-s', 'm', '-c', '1'],
                                        text=True, timeout=4).splitlines()
        for row in map(str.split, lines):
            if len(row) >= 4 and row[1].isdigit() and int(row[1]) in pids and row[3].isdigit():
                vram = (vram or 0) + int(row[3])
    return rss / 2**20, ticks / os.sysconf('SC_CLK_TCK'), vram


def measure(engine, binary):
    with ThreadingHTTPServer(('127.0.0.1', 0), Fixture) as http, TemporaryDirectory() as profile:
        http.results = Queue()
        Thread(target=http.serve_forever, daemon=True).start()
        url = f'http://127.0.0.1:{http.server_port}/'
        args = {'chrome': ['--headless', '--no-first-run', '--disable-sync', '--disable-extensions',
                           '--window-size=1280,800', '--user-data-dir=' + profile, url],
                'cef': ['--url=' + url, '--cache-path=' + profile],
                'servo': [url]}[engine]
        start = monotonic()
        child = subprocess.Popen([binary, *args], start_new_session=True, stdout=subprocess.DEVNULL,
                                 env=dict(os.environ, XDG_CONFIG_HOME=profile, XDG_CACHE_HOME=profile))
        try:
            ready = http.results.get(timeout=20)
            samples = http.results.get(timeout=20)
            duration = monotonic() - start
            rss, cpu, vram = resources(child.pid)
            return dict(engine=engine, ready_ms=round((ready-start)*1000, 2),
                        rss_mib=round(rss, 1), cpu_pct_one_core=round(100*cpu/duration, 1),
                        nvidia_mib=vram, click_to_raf_ms=round(median(samples), 2))
        finally:
            with suppress(ProcessLookupError):
                os.killpg(child.pid, signal.SIGTERM)
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()
            http.shutdown()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('engine', choices=['chrome', 'cef', 'servo'])
    parser.add_argument('binary')
    args = parser.parse_args()
    for _ in range(3):
        print(json.dumps(measure(args.engine, args.binary)), flush=True)
