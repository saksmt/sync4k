#!/usr/bin/env bash
# Fail when any Rust source file exceeds its line-count cap.
#
# Production sources: at most PRODUCTION_LIMIT lines.
# Test sources (any path with a `/tests/` component): at most TEST_LIMIT lines.
set -euo pipefail

PRODUCTION_LIMIT=300
TEST_LIMIT=1000

root="${1:-.}"

if [ -z "$root" ] || [ ! -d "$root" ]; then
  echo "check-file-sizes: repository root is not a directory: ${root:-<missing>}" >&2
  exit 2
fi

violations=0
scanned=0

while IFS= read -r -d '' file; do
  scanned=$((scanned + 1))

  # Files under a `tests/` path component are test sources; everything else
  # is a production source.
  case "/$file/" in
    */tests/*) limit=$TEST_LIMIT ;;
    *) limit=$PRODUCTION_LIMIT ;;
  esac

  lines=$((0 + $(wc -l < "$file")))
  if [ "$lines" -gt "$limit" ]; then
    echo "$file: $lines lines (limit $limit)"
    violations=$((violations + 1))
  fi
done < <(
  find "$root" \
    -type d \( -name .git -o -name target -o -name .pkgs \) -prune -o \
    -type f -name '*.rs' -print0
)

if [ "$violations" -gt 0 ]; then
  echo "check-file-sizes: $violations file(s) over the line limit" >&2
  exit 1
fi

echo "check-file-sizes: $scanned Rust file(s) within limits"
