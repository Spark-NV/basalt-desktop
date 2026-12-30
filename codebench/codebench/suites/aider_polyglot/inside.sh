#!/bin/bash
# Puts the bridge's socket on a local port, then starts the driver.
mkdir -p "$HOME"
socat TCP-LISTEN:18080,bind=127.0.0.1,fork,reuseaddr UNIX-CONNECT:/bridge/basalt.sock &
export OPENAI_API_BASE=http://127.0.0.1:18080/v1 OPENAI_API_KEY=none
exec python3 /suite/driver.py
