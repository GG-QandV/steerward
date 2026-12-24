// Service panel. Drawing and svcctl calls only; the logic lives in svcctl.
const Applet = imports.ui.applet;
const PopupMenu = imports.ui.popupMenu;
const Tooltips = imports.ui.tooltips;
const Gio = imports.gi.Gio;
const GLib = imports.gi.GLib;
const St = imports.gi.St;
const Mainloop = imports.mainloop;
const Util = imports.misc.util;
const Clutter = imports.gi.Clutter;
const Main = imports.ui.main;
const Settings = imports.ui.settings;
const Lib = imports.ui.appletManager.applets['svcpanel@gg'].figures;

const TICK_S = 3;
const SVCCTL = GLib.get_home_dir() + '/.local/bin/svcctl';
const CONFIRM_MS = 3000;
const LIST_MIN = 72; // three rows

function readFile(path) {
    const [ok, bytes] = GLib.file_get_contents(path);
    return ok ? imports.byteArray.toString(bytes) : '';
}

// Asynchronous svcctl call with a hard deadline; done(code, stdout, stderr)
function run(args, timeoutS, done) {
    let proc;
    try {
        proc = Gio.Subprocess.new([SVCCTL].concat(args),
            Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_PIPE);
    } catch (e) {
        done(-1, '', 'cannot start svcctl: ' + e.message);
        return;
    }
    let timer = Mainloop.timeout_add_seconds(timeoutS, () => {
        timer = 0;
        proc.force_exit();
        return false;
    });
    proc.communicate_utf8_async(null, null, (p, res) => {
        if (timer) Mainloop.source_remove(timer);
        try {
            const [, out, err] = p.communicate_utf8_finish(res);
            done(p.get_if_exited() ? p.get_exit_status() : -1, out || '', err || '');
        } catch (e) {
            done(-1, '', e.message);
        }
    });
}

function label(text, cls, width) {
    const l = new St.Label({ text: text, style_class: cls || 'sp4-cell', y_align: 2 });
    if (width) l.set_style('width: ' + width + 'px;');
    return l;
}

class SvcPanel extends Applet.TextApplet {
    constructor(metadata, orientation, panelHeight, instanceId) {
        super(orientation, panelHeight, instanceId);
        this.actor.add_style_class_name('sp4-panel');
        this.set_applet_tooltip('Steerward: open');

        this.menuManager = new PopupMenu.PopupMenuManager(this);
        this.menu = new Applet.AppletPopupMenu(this, orientation);
        this.menuManager.addMenu(this.menu);
        // own background and text colour for this menu only: the theme styles .menu its own way
        this.menu.actor.add_style_class_name('sp4-menu');
        this.menu.connect('open-state-changed', (menu, open) => this._onOpen(open));

        this.root = new St.BoxLayout({ vertical: true, style_class: 'sp4-root' });
        this.header = label('', 'sp4-header');
        this.rowsBox = new St.BoxLayout({ vertical: true });
        this.browserBox = new St.BoxLayout({ vertical: true });
        this.sumBox = new St.BoxLayout({ vertical: true });
        this.progBox = new St.BoxLayout({ vertical: true });
        this.topBox = new St.BoxLayout({ vertical: true });
        this.coresBox = new St.BoxLayout({ vertical: true });
        this.errorLabel = label('', 'sp4-error');
        // two blocks: machine memory, and what is running on it; the second one folds
        this.settings = new Settings.AppletSettings(this, metadata.uuid, instanceId);
        this.settings.bind('list-open', 'listOpen');
        this.settings.bind('list-height', 'listHeight');
        this.foldLabel = label('', 'sp4-cell');
        const software = new St.Button({ style_class: 'sp4-block', reactive: true, x_align: St.Align.START, child: this.foldLabel });
        software.connect('clicked', () => {
            this.listOpen = !this.listOpen;
            this._showList();
        });
        this.headBox = new St.BoxLayout({ vertical: true });
        const list = new St.BoxLayout({ vertical: true });
        for (const a of [this.rowsBox, this.browserBox, this.progBox]) list.add_actor(a);
        this.scroll = new St.ScrollView({ style_class: 'sp4-scroll' });
        this.scroll.set_policy(St.PolicyType.NEVER, St.PolicyType.AUTOMATIC);
        this.scroll.add_actor(list);
        this.gripLine = this._resizeGrip();
        this.errorLabel.clutter_text.line_wrap = true; // config errors can be long
        const gear = this._button('emblem-system-symbolic', 'Configure stacks', () => this._openConfig());
        gear.add_style_class_name('sp4-gear');
        this.header.x_expand = true;
        const top = this._line([this.header, new St.Bin({ child: gear })], 'sp4-top') /* Bin: not stretched */;
        for (const a of [top, this.sumBox, software, this.headBox, this.scroll, this.gripLine, this.topBox, this.coresBox, this.errorLabel]) {
            this.root.add_actor(a);
        }
        this.menu.box.add_actor(this.root);
        this._showList();

        this.cores = Math.max(1, (readFile('/proc/stat').match(/^cpu\d+/gm) || []).length);
        this.prevCpu = null;
        this.cpu = null;
        this.prevCores = [];
        this.coreCpu = [];
        this.mem = { total: 0, used: 0, swap: 0, swapTotal: 0 };
        this.usec = {};
        this.usecAt = 0;
        this.rows = {};
        this.rowsKey = '';
        this.autostart = {};
        this.busy = null;
        this.statusInFlight = false;
        this.topInFlight = false;
        this.removed = false;

        this._tick();
        this.timer = Mainloop.timeout_add_seconds(TICK_S, () => this._tick());
    }

    // collapsed state: only two /proc files, no processes spawned
    _tick() {
        try {
            const stat = readFile('/proc/stat');
            const cur = Lib.parseCpu(stat);
            this.cpu = Lib.cpuPct(this.prevCpu, cur);
            this.prevCpu = cur;
            // lines cpu0, cpu1… have the same format as the total line
            const cores = (stat.match(/^cpu\d+ .*$/gm) || []).map(Lib.parseCpu);
            this.coreCpu = cores.map((c, i) => Lib.cpuPct(this.prevCores[i], c));
            this.prevCores = cores;
            this.mem = Lib.parseMeminfo(readFile('/proc/meminfo'));
            this.set_applet_label(Lib.panelText(this.cpu, this.mem));
            if (this.menu.isOpen) {
                this.header.set_text(Lib.headerText(this.cpu, this.mem));
                this._showSums(); // same sample as the header
                this._showCores();
                this._refresh();
            }
        } catch (e) {
            global.logError('svcpanel: ' + e);
        }
        return true;
    }

    _onOpen(open) {
        if (!open) {
            this._endDrag(this.grip);
            return;
        }
        this.usec = {};
        this.header.set_text(Lib.headerText(this.cpu, this.mem));
        this._showCores();
        this._refresh();
        this._refreshAutostart();
    }

    _refresh() {
        if (!this.statusInFlight) {
            this.statusInFlight = true;
            run(['status', '--json'], 10, (code, out, err) => {
                this.statusInFlight = false;
                if (this.removed) return;
                try {
                    if (code !== 0) throw new Error(err.trim() || 'code ' + code);
                    this._showStacks(JSON.parse(out).stacks);
                    if (this.statusError) this.errorLabel.set_text('');
                    this.statusError = false;
                } catch (e) {
                    this.errorLabel.set_text('svcctl: ' + e.message);
                    this.statusError = true;
                }
            });
        }
        if (!this.topInFlight) {
            this.topInFlight = true;
            run(['top', '--json'], 10, (code, out) => {
                this.topInFlight = false;
                if (this.removed || code !== 0) return;
                try {
                    const data = JSON.parse(out);
                    this._showBrowsers(data.browsers || []);
                    this._showPrograms(data);
                    this._showTop(data.top);
                } catch (e) {
                    global.logError('svcpanel: ' + e);
                }
            });
        }
    }

    _refreshAutostart() {
        run(['autostart'], 20, (code, out) => {
            if (this.removed || code !== 0) return;
            this.autostart = Lib.parseAutostart(out);
            for (const id in this.rows) this._paintToggle(id);
        });
    }

    _button(icon, tip, onClick) {
        const button = new St.Button({ style_class: 'sp4-button', reactive: true, can_focus: true, track_hover: true });
        button.set_child(new St.Icon({ icon_name: icon, icon_type: St.IconType.SYMBOLIC, icon_size: 14 }));
        button.tip = new Tooltips.Tooltip(button, tip);
        button.connect('clicked', () => onClick(button));
        return button;
    }

    // the first press asks for confirmation, the second one runs
    _confirmed(button, action) {
        if (button.armed) {
            Mainloop.source_remove(button.armed);
            button.armed = 0;
            button.remove_style_class_name('sp4-confirm');
            action();
            return;
        }
        button.add_style_class_name('sp4-confirm');
        button.armed = Mainloop.timeout_add(CONFIRM_MS, () => {
            button.armed = 0;
            button.remove_style_class_name('sp4-confirm');
            return false;
        });
        this.errorLabel.set_text('Press again to confirm');
    }

    // grey 30×16 toggle: size is set here so the theme cannot change it
    _toggleActor(id) {
        const k = global.ui_scale;
        const area = new St.DrawingArea({ width: 30 * k, height: 16 * k });
        area.connect('repaint', () => {
            const cr = area.get_context();
            const [w, h] = area.get_surface_size();
            const on = !!this.autostart[id];
            const r = h / 2;
            const pill = inset => {
                cr.newSubPath();
                cr.arc(r, r, r - inset, Math.PI / 2, 3 * Math.PI / 2);
                cr.arc(w - r, r, r - inset, -Math.PI / 2, Math.PI / 2);
                cr.closePath();
            };
            const grey = v => cr.setSourceRGB(v / 255, (v + 4) / 255, (v + 11) / 255);
            pill(0.5 * k);
            if (on) {
                grey(122);
                cr.fill();
            } else {
                grey(90);
                cr.setLineWidth(k);
                cr.stroke();
            }
            cr.arc(on ? w - r : r, r, r - 2 * k, 0, 2 * Math.PI);
            grey(on ? 240 : 135);
            cr.fill();
            cr.$dispose();
        });
        return area;
    }

    _line(cells, cls) {
        const line = new St.BoxLayout({ style_class: cls || 'sp4-row' });
        for (const c of cells) line.add_actor(c);
        return line;
    }

    _buildRows(stacks) {
        for (const id in this.rows) this._disarm(this.rows[id]);
        this.rowsBox.destroy_all_children();
        this.rows = {};
        this.headBox.destroy_all_children(); // column titles stay above the scrolled rows
        this.headBox.add_actor(this._line([
            label('', 'sp4-dot'), label('Stack', 'sp4-name'), label('CPU', 'sp4-num'),
            label('RAM', 'sp4-num'), label('SW', 'sp4-num'), label('', 'sp4-buttons'), label('Auto', 'sp4-auto'),
        ], 'sp4-row sp4-head'));
        for (const s of stacks) {
            if (!Lib.validId(s.id)) continue;
            const row = {
                dot: label('●', 'sp4-dot'), name: label(s.title || s.id, 'sp4-name'),
                cpu: label('', 'sp4-num'), ram: label('', 'sp4-num'), swap: label('', 'sp4-num'),
                buttons: new St.BoxLayout({ style_class: 'sp4-buttons' }), list: [],
            };
            const stopped = s.state === 'stopped';
            const auto = new St.Button({ style_class: 'sp4-auto', reactive: true });
            if (s.id !== 'other') {
                if (stopped) {
                    row.list.push(this._button('media-playback-start-symbolic', 'Start', () => this._act('start', s.id)));
                } else {
                    row.list.push(this._button('media-playback-stop-symbolic', 'Stop',
                        b => this._confirmed(b, () => this._act('stop', s.id))));
                    row.list.push(this._button('view-refresh-symbolic', 'Restart',
                        b => this._confirmed(b, () => this._act('restart', s.id))));
                }
                row.list.push(this._button('utilities-terminal-symbolic', 'Logs', () => this._openLog(s.id)));
                // own toggle: PopupMenu.Switch takes its image and colour from the theme
                row.toggle = this._toggleActor(s.id);
                auto.set_child(row.toggle);
                auto.tip = new Tooltips.Tooltip(auto, 'Start at login');
                auto.connect('clicked', () => this._act('autostart', s.id, this.autostart[s.id] ? 'off' : 'on'));
            }
            for (const b of row.list) row.buttons.add_actor(b);
            this.rowsBox.add_actor(this._line(
                [row.dot, row.name, row.cpu, row.ram, row.swap, row.buttons, auto]));
            this.rows[s.id] = row;
            this._paintToggle(s.id);
        }
    }

    // a small ship's wheel, drawn here so no theme or icon file can change it
    _logo() {
        const k = global.ui_scale;
        const area = new St.DrawingArea({ width: 16 * k, height: 16 * k });
        area.connect('repaint', () => {
            const cr = area.get_context();
            const [w, h] = area.get_surface_size();
            const x = w / 2, y = h / 2, r = w / 2;
            const knob = 1.25 * k, reach = r - knob;
            cr.setSourceRGB(63 / 255, 107 / 255, 196 / 255);
            cr.setLineWidth(k);
            // six spokes through the rim, each ending in a round handle
            for (let i = 0; i < 6; i++) {
                const a = i * Math.PI / 3 - Math.PI / 2;
                const ex = x + Math.cos(a) * reach, ey = y + Math.sin(a) * reach;
                cr.moveTo(x, y);
                cr.lineTo(ex, ey);
                cr.stroke();
                cr.arc(ex, ey, knob, 0, 2 * Math.PI);
                cr.fill();
            }
            cr.setLineWidth(1.5 * k);
            cr.arc(x, y, r * 0.5, 0, 2 * Math.PI);
            cr.stroke();
            cr.arc(x, y, r * 0.17, 0, 2 * Math.PI);
            cr.fill();
            cr.$dispose();
        });
        return area;
    }

    _showList() {
        const open = !!this.listOpen;
        this.foldLabel.set_text((open ? '▾' : '▸') + ' Software and services');
        for (const a of [this.headBox, this.scroll, this.gripLine]) a.visible = open;
        this.scroll.set_style('max-height: ' + Math.max(LIST_MIN, this.listHeight) + 'px;');
    }

    // corner under the list: drag to change its height; grabbed the way Cinnamon resizes its menu
    _resizeGrip() {
        const grip = new St.Bin({ reactive: true, track_hover: true, style_class: 'sp4-grip', child: new St.Label({ text: '◢' }) });
        const line = new St.BoxLayout();
        line.add_actor(new St.Widget({ x_expand: true }));
        line.add_actor(grip);
        grip.connect('enter-event', () => global.set_cursor(imports.gi.Cinnamon.Cursor.RESIZE_BOTTOM_RIGHT));
        grip.connect('leave-event', () => { if (!this.drag) global.unset_cursor(); });
        grip.connect('button-press-event', (actor, event) => {
            if (event.get_button() !== Clutter.BUTTON_PRIMARY || this.drag) return false;
            const scale = global.ui_scale;
            const start = this.scroll.height / scale;
            // the menu may grow only down to the bottom of the screen
            const monitor = Main.layoutManager.findMonitorForActor(this.menu.actor);
            const [, menuY] = this.menu.actor.get_transformed_position();
            const free = (monitor.y + monitor.height - menuY - this.menu.actor.height) / scale;
            this.drag = { y: event.get_coords()[1], start: start, max: Math.max(LIST_MIN, start + free), device: event.get_device() };
            this.drag.device.grab(grip);
            this.drag.id = grip.connect('event', (a, e) => {
                if (e.type() === Clutter.EventType.MOTION) {
                    const height = this.drag.start + (e.get_coords()[1] - this.drag.y) / scale;
                    this.drag.height = Math.round(Math.max(LIST_MIN, Math.min(this.drag.max, height)));
                    this.scroll.set_style('max-height: ' + this.drag.height + 'px;');
                    return true;
                }
                if (e.type() === Clutter.EventType.BUTTON_RELEASE) {
                    this._endDrag(grip);
                    return true;
                }
                return false;
            });
            return true;
        });
        this.grip = grip;
        return line;
    }

    _endDrag(grip) {
        if (!this.drag) return;
        this.drag.device.ungrab();
        grip.disconnect(this.drag.id);
        if (this.drag.height) this.listHeight = this.drag.height;
        this.drag = null;
        global.unset_cursor();
    }

    _showStacks(stacks) {
        // rows are rebuilt only when the set, a title or "stopped/running" changes
        const shown = stacks.filter(s => !s.hidden);
        const key = JSON.stringify(shown.map(s => [s.id, s.title, s.state === 'stopped']));
        if (key !== this.rowsKey) {
            this._buildRows(shown);
            this.rowsKey = key;
        }
        const now = GLib.get_monotonic_time();
        const elapsed = this.usecAt ? now - this.usecAt : 0;
        for (const s of stacks) {
            const row = this.rows[s.id];
            if (!row) continue;
            const cpu = Lib.stackCpu(this.usec[s.id], s.cpu_usec, elapsed, this.cores);
            this.usec[s.id] = s.cpu_usec;
            // ○ stopped, ● anything else; the colour tells the state
            row.dot.set_text(s.state === 'stopped' ? '○' : '●');
            row.dot.set_style_class_name('sp4-dot sp4-' + s.state);
            row.cpu.set_text(this.busy === s.id ? '…' : cpu === null ? '—' : Lib.num(cpu, 1) + '%');
            row.ram.set_text(s.ram === null ? '—' : Lib.mbText(s.ram));
            row.swap.set_text(s.swap === null ? '—' : Lib.swapText(s.swap));
        }
        this.usecAt = now;
        this.stackSum = stacks.reduce((t, s) => ({ ram: t.ram + (s.ram || 0), swap: t.swap + (s.swap || 0) }), { ram: 0, swap: 0 });
        this._showSums();
    }

    _showBrowsers(browsers) {
        this.browserSum = browsers.reduce((t, b) => ({ ram: t.ram + b.ram, swap: t.swap + b.swap }), { ram: 0, swap: 0 });
        this.browserBox.destroy_all_children();
        for (const b of browsers) {
            this.browserBox.add_actor(this._softLine(b.name + ' · ' + b.procs + ' procs',
                Lib.num(b.cpu_pct, 1) + '%', b.ram, b.swap, b.name));
        }
        this._showSums();
    }

    _showPrograms(data) {
        const list = data.programs || [];
        const other = data.programs_other || { ram: 0, swap: 0 };
        this.programSum = list.reduce((t, p) => ({ ram: t.ram + p.ram, swap: t.swap + p.swap }),
            { ram: other.ram, swap: other.swap });
        this.zram = data.zram || 0;
        this.kernel = data.kernel || 0;
        this.progBox.destroy_all_children();
        for (const p of list) {
            this.progBox.add_actor(this._softLine(p.name + ' · ' + p.procs + ' procs', '', p.ram, p.swap,
                p.killable ? p.name : null));
        }
        this.progBox.add_actor(this._softLine('other and system', '', other.ram, other.swap));
        this._showSums();
    }

    // browser or program row: same columns as stacks, without the stack buttons
    _softLine(name, cpu, ram, swap, program) {
        const cells = [label('·', 'sp4-dot sp4-unknown'), label(name, 'sp4-name'), label(cpu, 'sp4-num'),
            label(Lib.mbText(ram), 'sp4-num'), label(Lib.swapText(swap), 'sp4-num')];
        if (program) cells.push(this._killButton(program));
        return this._line(cells);
    }

    // rows are rebuilt every 3 s, so the "armed" state is kept by name, not in the button
    _killButton(program) {
        const armed = () => this.armed && this.armed.name === program && GLib.get_monotonic_time() < this.armed.until;
        const button = new St.Button({ label: 'kill', style_class: armed() ? 'sp4-kill sp4-confirm' : 'sp4-kill',
            reactive: true, track_hover: true });
        button.connect('clicked', () => {
            if (!armed()) {
                this.armed = { name: program, until: GLib.get_monotonic_time() + 4000000 };
                button.add_style_class_name('sp4-confirm');
                this.errorLabel.set_text('Press again to kill ' + program);
                return;
            }
            this.armed = null;
            const force = this.stubborn === program;
            this.errorLabel.set_text('kill ' + program + '…');
            run(['kill', program, '--by', 'panel'].concat(force ? ['--force'] : []), 20, (code, out, err) => {
                if (this.removed) return;
                this.stubborn = code === 4 ? program : null;
                this.errorLabel.set_text(code === 0 ? out.trim() : (err.trim() || 'code ' + code));
                if (this.menu.isOpen) this._refresh();
            });
        });
        return button;
    }

    // "Memory" block: the rows add up to "Total", which equals the header
    _showSums() {
        if (!this.stackSum || !this.browserSum || !this.programSum) return;
        const parts = [
            ['Services', this.stackSum.ram, this.stackSum.swap],
            ['Browser', this.browserSum.ram, this.browserSum.swap],
            ['Programs', this.programSum.ram, this.programSum.swap],
            ['Compressed swap (zram)', this.zram, 0],
            ['Kernel', this.kernel, 0],
        ];
        const known = parts.reduce((t, p) => ({ ram: t.ram + p[1], swap: t.swap + p[2] }), { ram: 0, swap: 0 });
        parts.push(['Cache, drivers, other', Math.max(0, this.mem.used - known.ram), Math.max(0, this.mem.swap - known.swap)]);
        const line = (name, ram, swap, cls) => this._line([label('', 'sp4-dot'), label(name, 'sp4-name'),
            label('', 'sp4-num'), label(Lib.mbText(ram), 'sp4-num'), label(Lib.swapText(swap), 'sp4-num')], cls);
        this.sumBox.destroy_all_children();
        const titles = this._line([label('', 'sp4-dot'), label('Memory', 'sp4-name'), label('', 'sp4-num'),
            label('RAM', 'sp4-num'), label('SW', 'sp4-num')], 'sp4-sum sp4-head');
        // mark and wordmark sit in the free space of this line, so they add no height
        for (const a of [new St.Widget({ x_expand: true }), new St.Bin({ child: this._logo() }),
            label('steerward', 'sp4-brand', 68)]) titles.add_actor(a);
        this.sumBox.add_actor(titles);
        for (const p of parts) this.sumBox.add_actor(line(p[0], p[1], p[2], 'sp4-sum'));
        // available memory (MemAvailable) in blue, after the used figures
        const total = line('Total / available', this.mem.used, this.mem.swap, 'sp4-sum sp4-total');
        total.add_actor(label(Lib.mbText(this.mem.total - this.mem.used), 'sp4-num sp4-avail'));
        total.get_children()[1].clutter_text.set_markup('Total / <span foreground="#3f6bc4">available</span>');
        this.sumBox.add_actor(total);
    }

    _showTop(top) {
        this.topBox.destroy_all_children();
        this.topBox.add_actor(label('Top CPU', 'sp4-head sp4-title'));
        for (const p of top.slice(0, 3)) {
            this.topBox.add_actor(this._line([label('', 'sp4-dot'), label(p.name, 'sp4-name'),
                label(Lib.num(p.cpu_pct, 1) + '%', 'sp4-num')], 'sp4-sum'));
        }
    }

    // per processor, 4 in a row: shows when the load sits on one or two of them
    _showCores() {
        this.coresBox.destroy_all_children();
        this.coresBox.add_actor(label('Processors', 'sp4-head sp4-title'));
        for (let i = 0; i < this.coreCpu.length; i += 4) {
            this.coresBox.add_actor(this._line(this.coreCpu.slice(i, i + 4).map(
                (v, j) => this._core(i + j + 1, v)), 'sp4-cores'));
        }
    }

    // number in grey, load in its own field
    _core(n, v) {
        return this._line([label(String(n), 'sp4-cnum'),
            label(v === null ? '—' : Math.round(v) + '%', v !== null && v >= 80 ? 'sp4-cval sp4-chot' : 'sp4-cval')],
            'sp4-ccell');
    }

    _paintToggle(id) {
        const row = this.rows[id];
        if (row && row.toggle) row.toggle.queue_repaint();
    }

    _act(cmd, id, value) {
        if (this.busy) {
            this.errorLabel.set_text('An action is already running on stack ' + this.busy);
            return;
        }
        this.busy = id;
        this.errorLabel.set_text(cmd + ' ' + id + '…');
        const args = value ? [cmd, id, value] : [cmd, id];
        run(args.concat(['--by', 'panel']), 400, (code, out, err) => {
            this.busy = null;
            if (this.removed) return;
            this.errorLabel.set_text(code === 0 ? out.trim() : (err.trim() || 'code ' + code));
            if (this.menu.isOpen) {
                this._refresh();
                this._refreshAutostart();
            }
        });
    }

    // the one config file: stack members, titles, order and which rows are hidden
    _openConfig() {
        this.menu.close();
        const path = GLib.getenv('SVCCTL_REGISTRY') || GLib.get_user_config_dir() + '/svcpanel/stacks.toml';
        Util.spawn(['xdg-open', path]);
    }

    _openLog(id) {
        this.menu.close();
        Util.spawn(['x-terminal-emulator', '-e',
            'bash -c "' + SVCCTL + ' logs ' + id + ' --tail 200 | less +G"']);
    }

    _disarm(row) {
        for (const b of row.list) {
            if (b.armed) Mainloop.source_remove(b.armed);
            b.armed = 0;
        }
    }

    on_applet_clicked() {
        this.menu.toggle();
    }

    on_applet_removed_from_panel() {
        this.removed = true;
        this._endDrag(this.grip);
        this.settings.finalize();
        if (this.timer) Mainloop.source_remove(this.timer);
        this.timer = 0;
        for (const id in this.rows) this._disarm(this.rows[id]);
        this.menu.destroy();
    }
}

function main(metadata, orientation, panelHeight, instanceId) {
    return new SvcPanel(metadata, orientation, panelHeight, instanceId);
}
