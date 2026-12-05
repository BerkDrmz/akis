#!/bin/bash
exec "$(dirname "$0")/register-chrome.command" --browser firefox "$@"
