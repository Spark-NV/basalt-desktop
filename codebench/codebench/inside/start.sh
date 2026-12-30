#!/bin/bash
# Puts the bridge's socket on a local port, then starts the shared driver.
mkdir -p "$HOME"
socat TCP-LISTEN:18080,bind=127.0.0.1,fork,reuseaddr UNIX-CONNECT:/bridge/basalt.sock &
exec python3 /inside/driver.py
