"""Reads the graphics card while a model works: time, watts, memory, load, temperature."""
import subprocess
import threading
import time

QUERY = "power.draw,memory.used,utilization.gpu,temperature.gpu"


class Sampler:
    def __init__(self, path, every=2):
        self.path, self.every, self.proc = path, every, None

    def __enter__(self):
        self.path.parent.mkdir(parents=True, exist_ok=True)
        try:
            self.proc = subprocess.Popen(
                ["nvidia-smi", f"--query-gpu={QUERY}", "--format=csv,noheader,nounits", "-l", str(self.every)],
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        except OSError:
            return self
        threading.Thread(target=self._read, daemon=True).start()
        return self

    def _read(self):
        with open(self.path, "a") as out:
            for line in self.proc.stdout:
                try:
                    values = [float(x) for x in line.split(",")]
                except ValueError:
                    continue
                if len(values) == 4:
                    out.write(",".join(str(v) for v in [round(time.time(), 1), *values]) + "\n")
                    out.flush()

    def __exit__(self, *_):
        if self.proc:
            self.proc.terminate()
            self.proc.wait()
