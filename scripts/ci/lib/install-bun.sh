# Sourced by scripts/ci/*.sh. Installs bun, retrying transient download
# failures (curl error 618 etc.) instead of failing the whole job.
for attempt in 1 2 3 4 5; do
  if curl -fsSL --retry 3 --retry-delay 2 https://bun.sh/install | bash; then
    break
  fi
  if [ "$attempt" = 5 ]; then
    echo "install-bun: giving up after $attempt attempts" >&2
    exit 1
  fi
  sleep $((attempt * 5))
done
