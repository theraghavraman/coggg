#!/bin/bash
# diff.sh SCRIPT [ARGS]: the same script without and with machine code; shows the differences
$CJS --no-jit --shell "$@" > /tmp/a.txt 2>&1; $CJS --shell "$@" > /tmp/b.txt 2>&1
echo "lines: $(wc -l < /tmp/a.txt) / $(wc -l < /tmp/b.txt)"
diff /tmp/a.txt /tmp/b.txt | head -40 | cut -c1-1200
