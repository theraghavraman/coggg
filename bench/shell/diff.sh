#!/bin/bash
# diff.sh SCRIPT SEED N: the same script without and with machine code; shows the first difference
$CJS --no-jit --shell "$1" "$2" "$3" > /tmp/a.txt 2>&1; $CJS --shell "$1" "$2" "$3" > /tmp/b.txt 2>&1
echo "lines: $(wc -l < /tmp/a.txt) / $(wc -l < /tmp/b.txt)"
diff /tmp/a.txt /tmp/b.txt | head -6 | cut -c1-600
