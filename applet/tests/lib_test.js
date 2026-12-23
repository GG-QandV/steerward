// cjs applet/tests/lib_test.js  (from the repository root)
imports.searchPath.unshift('applet/svcpanel@gg');
const L = imports.figures;
let failed = 0;
function eq(name, a, b) {
    if (JSON.stringify(a) !== JSON.stringify(b)) {
        failed++;
        print('FAIL ' + name + ': ' + JSON.stringify(a) + ' != ' + JSON.stringify(b));
    }
}
const c0 = L.parseCpu('cpu  10 0 10 70 10 0 0 0 0 0\ncpu0 1');
const c1 = L.parseCpu('cpu  60 0 10 110 20 0 0 0 0 0');
eq('cpu', L.cpuPct(c0, c1), 50);
eq('cpu without previous sample', L.cpuPct(null, c1), null);
eq('cpu garbage', L.parseCpu('x'), null);
const m = L.parseMeminfo('MemTotal: 2097152 kB\nMemAvailable: 1048576 kB\nSwapTotal: 2097152 kB\nSwapFree: 1048576 kB');
eq('mem', [m.total, m.used, m.swap], [2147483648, 1073741824, 1073741824]);
eq('panel', L.panelText(3.4, m), 'CPU 3% · RAM 1024MB 50% · SW 1,00GB 50%');
eq('header', L.headerText(null, m), 'CPU — · RAM 1024/2048MB 50% · SW 1,00GB 50%');
eq('swap', [L.swapText(141 * 1048576), L.swapText(6 * 1073741824)], ['0,14GB', '6,00GB']);
eq('share without swap', L.pct(0, 0), '0%');
eq('ram', [L.mbText(1558 * 1048576), L.mbText(0)], ['1558MB', '0MB']);
eq('stack cpu', L.stackCpu(0, 1000000, 1000000, 4), 25);
eq('stack cpu first time', L.stackCpu(undefined, 5, 1, 4), null);
eq('autostart', L.parseAutostart('a   on\nb off\ngarbage'), { a: true, b: false });
eq('id', [L.validId('a-b_1'), L.validId('a;rm'), L.validId('')], [true, false, false]);
print(failed ? 'failed: ' + failed : 'all checks passed');
if (failed) imports.system.exit(1);
