#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "fake-ast-grep 1"
  exit 0
fi
src="$5"
offset=$(grep -bo '<<' "$src" | head -1 | cut -d: -f1)
end=$((offset + 2))
printf '[{"range":{"byteOffset":{"start":%s,"end":%s}},"replacement":">>","replacementOffsets":{"start":%s,"end":%s},"metaVariables":{}}]' "$offset" "$end" "$offset" "$end"
