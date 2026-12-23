#!/bin/sh
# applet/panel.sh add|remove — add or remove the applet on the Cinnamon panel.
python3 -I - "$1" <<'PY'
import ast, subprocess, sys
def get(k): return subprocess.check_output(['gsettings', 'get', 'org.cinnamon', k], text=True).strip()
def put(k, v): subprocess.check_call(['gsettings', 'set', 'org.cinnamon', k, v])
items = ast.literal_eval(get('enabled-applets'))
have = [x for x in items if ':svcpanel@gg:' in x]
if sys.argv[1] == 'add':
    if have: sys.exit('already on the panel')
    n = int(get('next-applet-id'))
    put('enabled-applets', str(items + [f'panel1:right:0:svcpanel@gg:{n}']))
    put('next-applet-id', str(n + 1))
elif sys.argv[1] == 'remove':
    put('enabled-applets', str([x for x in items if x not in have]))
else:
    sys.exit('add|remove')
print('done')
PY
