#!/usr/bin/env python3
"""Rebuild S3UI on save and replace the running app after successful builds."""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time


ROOT = Path(__file__).resolve().parent.parent
WATCH_DIRS = ("src", "assets", ".cargo")
WATCH_FILES = ("Cargo.toml", "Cargo.lock", "build.rs", "rust-toolchain", "rust-toolchain.toml")


def snapshot():
    paths = [ROOT / name for name in WATCH_FILES]
    for name in WATCH_DIRS:
        paths.extend(path for path in (ROOT / name).rglob("*") if path.is_file())

    files = {}
    for path in paths:
        try:
            stat = path.stat()
        except FileNotFoundError:
            continue
        files[path] = (stat.st_ino, stat.st_mtime_ns, stat.st_size)
    return files


def stop(process):
    if process is None or process.poll() is not None:
        return

    try:
        os.killpg(process.pid, signal.SIGTERM)
        process.wait(timeout=3)
    except ProcessLookupError:
        process.wait()
    except subprocess.TimeoutExpired:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.wait()


def build(cargo):
    process = subprocess.Popen(
        [cargo, "build", "--locked", "--bin", "s3ui", "--message-format=json-render-diagnostics"],
        cwd=ROOT,
        start_new_session=True,
        stdout=subprocess.PIPE,
        text=True,
    )
    executable = None
    try:
        with process.stdout:
            for line in process.stdout:
                try:
                    message = json.loads(line)
                except json.JSONDecodeError:
                    sys.stdout.write(line)
                    continue

                if message.get("reason") == "compiler-message":
                    sys.stderr.write(message["message"].get("rendered") or "")
                elif message.get("reason") == "compiler-artifact" and message.get("executable"):
                    executable = message["executable"]
        return executable if process.wait() == 0 else None
    finally:
        stop(process)


def watch(cargo):
    app = None
    try:
        print("Watching S3UI for changes. Press Ctrl-C to stop.", flush=True)
        previous = None
        while True:
            current = snapshot()
            if current == previous:
                time.sleep(0.35)
                continue

            previous = current
            executable = build(cargo)
            if executable is None:
                print("Build failed. Waiting for changes.", flush=True)
                continue

            stop(app)
            print("Launching S3UI…", flush=True)
            app = subprocess.Popen([executable], cwd=ROOT, start_new_session=True)
    finally:
        stop(app)


def interrupt(_signum, _frame):
    raise KeyboardInterrupt


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, interrupt)
    try:
        watch(sys.argv[1] if len(sys.argv) > 1 else "cargo")
    except KeyboardInterrupt:
        print("\nStopped live reload.")
    except OSError as error:
        sys.exit(f"Live reload could not continue: {error}")
