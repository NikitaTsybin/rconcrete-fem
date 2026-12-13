// Loaded only on request. Keep the last sessions on this origin, including
// frames immediately before a tab stops responding or is reloaded.
const prefix = 'fem.graphics.v1.';
function keys() {
    return Object.keys(localStorage).filter(k => k.startsWith(prefix)).sort().reverse();
}

export function showReport(container) {
    const reports = keys().map(k => JSON.parse(localStorage.getItem(k)));
    const panel = container.querySelector('.startup-panel');
    panel.style.maxWidth = '68rem';
    panel.replaceChildren();
    const heading = document.createElement('h1');
    heading.textContent = reports.length ? 'Журнал графики FEM' : 'Записей пока нет';
    panel.append(heading);
    if (!reports.length) return;
    const download = document.createElement('a');
    download.textContent = 'Скачать журнал JSON';
    download.style.color = '#83d6ff';
    download.download = 'fem-graphics.json';
    download.href = URL.createObjectURL(new Blob([JSON.stringify(reports, null, 2)], {type:'application/json'}));
    panel.append(download);
    for (const r of reports) {
        const pre = document.createElement('pre');
        pre.textContent = [new Date(r.started).toLocaleString(), r.backend, r.browser,
            ...r.events.map(e => e.join(' ')), JSON.stringify(r.samples.at(-1))].join('\n');
        panel.append(pre);
    }
}

export function monitor() {
    const log = {started: Date.now(), browser: navigator.userAgent, samples: [], events: []};
    const key = prefix + log.started;
    const ms = () => Math.round(performance.now());
    let memory, submissions = 0, frames = 0, lastFrame = ms(), longest = 0;
    let waiting = null, completed = 0, queue, wheel = 0, moves = 0;
    const badge = document.createElement('a');
    badge.textContent = 'Журнал графики';
    badge.href = '?diagnostics=report';
    badge.target = '_blank';
    badge.rel = 'noopener';
    badge.style.cssText = 'position:fixed;right:4px;top:2px;z-index:10;background:#12344b;color:#fff;padding:2px 7px;font-size:12px';
    document.body.append(badge);
    try { for (const old of keys().slice(2)) localStorage.removeItem(old); } catch {}
    function save() {
        log.backend = document.documentElement.dataset.graphicsBackend || 'startup';
        try { localStorage.setItem(key, JSON.stringify(log)); }
        catch { badge.textContent = 'Журнал не сохраняется'; }
    }
    function record(kind, error = '') {
        log.events.push([ms(), kind, String(error?.stack ? error + '\n' + error.stack : error).slice(0, 4096)]);
        if (log.events.length > 20) log.events.shift();
        save();
    }
    addEventListener('error', e => record('error', e.error || e.message));
    addEventListener('unhandledrejection', e => record('rejection', e.reason));
    addEventListener('webglcontextlost', e => record('WebGL lost', e.statusMessage), true);
    addEventListener('visibilitychange', () => record(document.visibilityState));
    addEventListener('pagehide', () => record('pagehide'));
    addEventListener('wheel', () => wheel++, {capture:true, passive:true});
    addEventListener('pointermove', () => moves++, true);
    // eframe reports Rust panics to console.error before stopping the render loop.
    const originalError = console.error;
    console.error = function (...args) {
        if (typeof args[0] === 'string' && /panicked at|wasm trap|wgpu error/i.test(args[0])) {
            record('WASM', args[0]);
        }
        originalError.apply(this, args);
    };
    const adapter = globalThis.GPUAdapter?.prototype;
    if (adapter) {
        const request = adapter.requestDevice;
        adapter.requestDevice = async function (...args) {
            const device = await request.apply(this, args);
            device.lost.then(info => record('WebGPU lost', info.reason + ' ' + info.message));
            device.addEventListener('uncapturederror', e => record('WebGPU', e.error.message));
            queue = device.queue;
            const submit = queue.submit;
            queue.submit = function (...buffers) {
                const result = submit.apply(this, buffers);
                submissions++;
                return result;
            };
            return device;
        };
    }
    const gl = globalThis.WebGL2RenderingContext?.prototype;
    if (gl) {
        const draw = gl.drawElementsInstanced;
        gl.drawElementsInstanced = function (...args) {
            submissions++;
            return draw.apply(this, args);
        };
    }
    function tick() {
        const now = ms();
        longest = Math.max(longest, now - lastFrame);
        lastFrame = now;
        frames++;
        requestAnimationFrame(tick);
    }
    requestAnimationFrame(tick);
    setInterval(() => {
        const now = ms();
        log.samples.push({ms:now, frames, longest, sinceFrame:now-lastFrame, submissions, completed,
            pendingMs:waiting === null ? 0 : now-waiting, wasmMiB:memory?.buffer.byteLength/1048576,
            wheel, moves, hidden:document.hidden});
        if (log.samples.length > 180) log.samples.shift();
        save();
        if (queue && waiting === null && submissions > completed) {
            const target = submissions;
            waiting = now;
            queue.onSubmittedWorkDone().then(() => {
                completed = target;
                waiting = null;
            }, error => record('WebGPU queue', error));
        }
        frames = longest = moves = wheel = 0;
    }, 1000);
    return {setMemory(value) { memory = value; }};
}
