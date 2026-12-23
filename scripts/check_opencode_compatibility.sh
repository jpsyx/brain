#!/bin/sh
set -eu

if [ "$#" -eq 0 ]; then
    set -- "${OPENCODE_CMD:-opencode}"
fi
open_code_bin=$1
shift

probe_root=$(mktemp -d "${TMPDIR:-/tmp}/brain-opencode-compatibility.XXXXXX")
registry_pid=""
cleanup() {
    if [ -n "$registry_pid" ]; then
        kill "$registry_pid" 2>/dev/null || true
    fi
    rm -rf "$probe_root"
}
trap cleanup EXIT HUP INT TERM

probe_home="$probe_root/home"
probe_workspace="$probe_root/workspace"
probe_lifecycle="$probe_root/lifecycle"
mkdir -p "$probe_home" "$probe_workspace/.brain/hooks" "$probe_lifecycle"

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cp "$script_dir/opencode_brain_plugin.js" "$probe_lifecycle/opencode_brain_plugin.js"
cp "$script_dir/agent_session_start_hook.py" "$probe_lifecycle/agent_session_start_hook.py"
cp "$script_dir/agent_session_stop_hook.py" "$probe_lifecycle/agent_session_stop_hook.py"
cp "$script_dir/agent_session_start_hook.py" "$probe_workspace/.brain/hooks/agent_session_start_hook.py"
cp "$script_dir/agent_session_stop_hook.py" "$probe_workspace/.brain/hooks/agent_session_stop_hook.py"

plugin_uri=$(python3 -c 'import pathlib, sys; print(pathlib.Path(sys.argv[1]).resolve().as_uri())' "$probe_lifecycle/opencode_brain_plugin.js")

# Start a fast local 127.0.0.1 404 npm registry only inside this isolated fixture.
port_file="$probe_root/registry.port"
python3 - "$port_file" <<'PY' &
import http.server, socketserver, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()
    def log_message(self, *args):
        pass
with socketserver.TCPServer(("127.0.0.1", 0), H) as httpd:
    with open(sys.argv[1], "w") as f:
        f.write(str(httpd.server_address[1]))
    httpd.serve_forever()
PY
registry_pid=$!

wait_i=0
while [ ! -s "$port_file" ] && [ "$wait_i" -lt 50 ]; do
    sleep 0.02
    wait_i=$((wait_i + 1))
done
registry_url="http://127.0.0.1:$(cat "$port_file")"

config=$(python3 -c 'import json, sys; print(json.dumps({
    "default_agent": "brain",
    "plugin": [sys.argv[1]],
    "agent": {"brain": {"mode": "primary", "prompt": "Brain compatibility probe", "permission": {"skill": {"*": "deny", "probe": "allow"}}}},
    "mcp": {"brain_ws_probe": {"type": "local", "command": ["/usr/bin/true"], "enabled": False}},
    "skills": {"paths": []}
}))' "$plugin_uri")

run_probe() {
    (
        cd "$probe_workspace"
        HOME="$probe_home" \
        XDG_CONFIG_HOME="$probe_home/config" \
        XDG_CACHE_HOME="$probe_home/cache" \
        XDG_DATA_HOME="$probe_home/data" \
        XDG_STATE_HOME="$probe_home/state" \
        BRAIN_ROOT="$probe_workspace" \
        BRAIN_AGENT_KIND=opencode \
        BRAIN_LIFECYCLE_DIR="$probe_lifecycle" \
        OPENCODE_CONFIG_CONTENT="$config" \
        OPENCODE_DISABLE_AUTOUPDATE=1 \
        OPENCODE_DISABLE_DEFAULT_PLUGINS=1 \
        npm_config_registry="$registry_url" \
        "$open_code_bin" "$@"
    )
}

version=$(run_probe "$@" --version 2>&1 | awk 'NR == 1 {print $1}')
help=$(run_probe "$@" --help 2>&1)
for option in --agent --prompt --session; do
    printf '%s\n' "$help" | grep -F -- "$option" >/dev/null
done

session_help=$(run_probe "$@" session list --help 2>&1)
printf '%s\n' "$session_help" | grep -F -- '--format' >/dev/null
printf '%s\n' "$session_help" | grep -i -- 'json' >/dev/null

session_json=$(run_probe "$@" session list --format json --pure)
printf '%s' "$session_json" | python3 -c 'import json,sys; raw=sys.stdin.read(); value=[] if not raw.strip() else json.loads(raw); assert isinstance(value, list)'

config_help=$(run_probe "$@" debug config --help 2>&1)
printf '%s\n' "$config_help" | grep -F -- '--pure' >/dev/null

pure_resolved=$(run_probe "$@" debug config --pure)
printf '%s' "$pure_resolved" | python3 -c 'import json,sys; value=json.load(sys.stdin); assert isinstance(value, dict)'

# A resume ID makes the plugin call its session bridge while it loads. The probe
# holds no launch grant, so the bridge must refuse and nothing may report ready.
resolved=$(BRAIN_OPENCODE_RESUME_ID=brain-compatibility-probe run_probe "$@" debug config)
printf '%s' "$resolved" | python3 -c 'import json,sys; value=json.load(sys.stdin); assert isinstance(value, dict)'

if ! grep -qs 'event=opencode reason=session_start_bridge-grant-revoked' \
    "$probe_home"/.cache/brain/logs/*__hook__*.log; then
    printf 'OpenCode did not initialize the Brain plugin: its bridge refusal was not logged\n' >&2
    exit 1
fi
if [ -e "$probe_lifecycle/ready" ]; then
    printf 'Brain OpenCode plugin reported ready without a launch grant\n' >&2
    exit 1
fi

printf 'OpenCode %s is compatible with Brain\n' "$version"
