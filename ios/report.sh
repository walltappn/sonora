#!/bin/bash
# Runs a command, and on failure puts what went wrong where the run's summary page shows it.
log=$(mktemp)
"$@" 2>&1 | tee "$log" | grep -vE '^ +(Compiling|Downloaded|builtin-|cd |/Applications)'
status=${PIPESTATUS[0]}
if [ "$status" -ne 0 ]; then
  said=$(grep -E -A6 '(^|[: ])error(\[|:)|fatal error|Undefined symbols|panicked at' "$log" | head -c 12000)
  text=$(printf '%s\n--- end of log ---\n%s' "$said" "$(tail -n 25 "$log" | cut -c1-400)")
  text=${text//'%'/%25}
  text=${text//$'\r'/}
  echo "::error::${text//$'\n'/%0A}"
fi
exit "$status"
