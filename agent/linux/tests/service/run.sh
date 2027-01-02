#!/bin/sh
# Installs the agent as a service in a container with a systemd of its own, and
# uses it: `a_service_through_a_real_relay` in ../relay.rs. This computer is
# left as it is. Needs podman, and target/debug/hawk-relay.
set -eu
cd "$(dirname "$0")/../../../.."

test=$(cargo test --locked -p hawk-agent --test relay --no-run 2>&1 | sed -n 's/.*(\(target.*\))$/\1/p')
# What a release has, without what's for debugging: small enough to check quickly.
cargo build -q --locked -p hawk-agent -p hawk-setup
mkdir -p target/service-test
for program in hawk-agent hawk-setup; do strip -o "target/service-test/$program" "target/debug/$program"; done
podman build -q -t hawk-agent-test agent/linux/tests/service
box=$(podman run -d --rm --systemd=always --cap-add=SYS_ADMIN,SYS_NICE -v "$PWD:/hawk:ro" hawk-agent-test)
trap 'podman stop -t 1 "$box" >/dev/null' EXIT

for _ in $(seq 50); do
    # "degraded" too: a container lacks some of what it would start.
    podman exec "$box" systemctl is-system-running 2>/dev/null | grep -Eq 'running|degraded' && break
    sleep 0.2
done
# Where cargo built it is where the test looks for the agent.
podman exec "$box" sh -c "mkdir -p '$(dirname "$PWD")' && ln -s /hawk '$PWD'"
podman exec -w "$PWD/agent/linux" -e HAWK_RELAY_BIN=target/debug/hawk-relay \
    -e HAWK_TEST_SERVICE=kim -e HAWK_TEST_SESSION=desk=sam -e HAWK_TEST_RELEASE=/hawk/target/service-test \
    -e PULSE_COOKIE=/home/sam/.config/pulse/cookie "$box" \
    "/hawk/$test" --include-ignored a_service || {
    podman exec "$box" journalctl --no-pager -o cat -u hawk-agent -u hawk-agent-update -u desk
    exit 1
}
