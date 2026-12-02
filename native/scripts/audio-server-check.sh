#!/usr/bin/env bash
# Checks the audio engine against a PRIVATE sound server (PipeWire + its PulseAudio front end),
# the path a Linux desktop actually uses: devices are listed, a tone is played to the default
# output and recorded back from that output's monitor.
#
#   native/scripts/audio-server-check.sh
#
# Nothing here touches the sound server, the devices or the session bus of whoever runs it: the
# three daemons get their own runtime, config and state directories under native/target, every
# hardware monitor is switched off, and the only devices are a null sink and a null source. Each
# daemon is stopped by its PID. Needs pipewire, pipewire-pulse and wireplumber on the PATH.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
RIG="$NATIVE/target/audio-rig"

for tool in pipewire pipewire-pulse wireplumber; do
  command -v "$tool" >/dev/null || { echo "audio-server-check: $tool is not installed" >&2; exit 2; }
done

cd "$NATIVE"
cargo build -q -p pa-audio --example server_probe

rm -rf "$RIG"
mkdir -p "$RIG/run" "$RIG/config/pipewire/pipewire.conf.d" \
  "$RIG/config/wireplumber/wireplumber.conf.d" "$RIG/state" "$RIG/log"
chmod 700 "$RIG/run"

cat > "$RIG/config/pipewire/pipewire.conf.d/10-null-devices.conf" <<'CONF'
context.objects = [
    { factory = adapter
        args = {
            factory.name     = support.null-audio-sink
            node.name        = "rig_speakers"
            node.description = "Rig Speakers"
            media.class      = "Audio/Sink"
            audio.position   = [ FL FR ]
            monitor.channel-volumes = true
        }
    }
    { factory = adapter
        args = {
            factory.name     = support.null-audio-sink
            node.name        = "rig_microphone"
            node.description = "Rig Microphone"
            media.class      = "Audio/Source/Virtual"
            audio.position   = [ MONO ]
        }
    }
]
CONF
cat > "$RIG/config/wireplumber/wireplumber.conf.d/10-no-hardware.conf" <<'CONF'
wireplumber.profiles = {
  main = {
    hardware.audio = disabled
    hardware.bluetooth = disabled
    hardware.video-capture = disabled
  }
}
CONF

rig_env=(env -u DBUS_SESSION_BUS_ADDRESS -u PULSE_SERVER -u PULSE_RUNTIME_PATH -u PIPEWIRE_REMOTE
  XDG_RUNTIME_DIR="$RIG/run" XDG_CONFIG_HOME="$RIG/config" XDG_STATE_HOME="$RIG/state")
pids=()
stop() {
  for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
}
trap stop EXIT

wait_for() { # path, what
  for _ in $(seq 100); do [ -e "$1" ] && return 0; sleep 0.1; done
  echo "audio-server-check: $2 did not come up (see $RIG/log)" >&2; exit 2
}

"${rig_env[@]}" pipewire > "$RIG/log/pipewire.log" 2>&1 & pids+=($!)
wait_for "$RIG/run/pipewire-0" "pipewire"
"${rig_env[@]}" wireplumber > "$RIG/log/wireplumber.log" 2>&1 & pids+=($!)
"${rig_env[@]}" pipewire-pulse > "$RIG/log/pipewire-pulse.log" 2>&1 & pids+=($!)
wait_for "$RIG/run/pulse/native" "pipewire-pulse"
sleep 1 # the session manager needs a moment to pick the defaults

"${rig_env[@]}" "$NATIVE/target/debug/examples/server_probe"
