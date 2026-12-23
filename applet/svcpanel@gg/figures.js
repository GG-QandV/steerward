// Calculations and parsing without Cinnamon, so they can be tested separately.
function parseCpu(text) {
    const f = text.split('\n')[0].trim().split(/\s+/).slice(1, 9).map(Number);
    if (f.length < 8 || f.some(isNaN)) return null;
    return { total: f.reduce((a, b) => a + b, 0), idle: f[3] + f[4] };
}

function cpuPct(prev, cur) {
    if (!prev || !cur || cur.total <= prev.total) return null;
    const dt = cur.total - prev.total;
    return Math.max(0, Math.min(100, 100 * (dt - (cur.idle - prev.idle)) / dt));
}

function parseMeminfo(text) {
    const kb = key => {
        const m = text.match(new RegExp('^' + key + ':\\s+(\\d+)', 'm'));
        return m ? Number(m[1]) * 1024 : 0;
    };
    return {
        total: kb('MemTotal'),
        used: kb('MemTotal') - kb('MemAvailable'),
        swap: kb('SwapTotal') - kb('SwapFree'),
        swapTotal: kb('SwapTotal'),
    };
}

var MB = 1048576;

function num(v, digits) {
    return v.toFixed(digits).replace('.', ',');
}

// RAM is always whole MB, swap is always GB with two decimals
function mbText(bytes) {
    return Math.round(bytes / MB) + 'MB';
}

function swapText(bytes) {
    return num(bytes / (MB * 1024), 2) + 'GB';
}

// share in use; 0% when there is no swap
function pct(used, total) {
    return (total > 0 ? Math.round(100 * used / total) : 0) + '%';
}

function panelText(cpu, mem) {
    return 'CPU ' + (cpu === null ? '—' : Math.round(cpu) + '%') +
        ' · RAM ' + mbText(mem.used) + ' ' + pct(mem.used, mem.total) +
        ' · SW ' + swapText(mem.swap) + ' ' + pct(mem.swap, mem.swapTotal);
}

function headerText(cpu, mem) {
    return 'CPU ' + (cpu === null ? '—' : Math.round(cpu) + '%') +
        ' · RAM ' + Math.round(mem.used / MB) + '/' + mbText(mem.total) + ' ' + pct(mem.used, mem.total) +
        ' · SW ' + swapText(mem.swap) + ' ' + pct(mem.swap, mem.swapTotal);
}

function stackCpu(prevUsec, curUsec, elapsedUsec, cores) {
    if (prevUsec === undefined || prevUsec === null || curUsec === null || elapsedUsec <= 0) return null;
    return Math.max(0, (curUsec - prevUsec) * 100 / (elapsedUsec * cores));
}

// "id  on|off", one per line
function parseAutostart(text) {
    const out = {};
    for (const line of text.split('\n')) {
        const m = line.match(/^([A-Za-z0-9_-]+)\s+(on|off)\s*$/);
        if (m) out[m[1]] = m[2] === 'on';
    }
    return out;
}

function validId(id) {
    return /^[A-Za-z0-9_-]+$/.test(id);
}
