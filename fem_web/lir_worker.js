// Keep the large source FE model inside this worker, never on the UI thread.
let core;
self.onmessage = async ({data}) => {
    try {
        if (!core) {
            self.postMessage({kind:'progress', payload:'Подготовка фонового импорта LIR…'});
            core = await import('./pkg/slab_contours_web.js');
            await core.default();
        }
        const progress = payload => self.postMessage({kind:'progress', payload});
        if (data.kind === 'read') {
            const payload = core.lir_worker_read(data.bytes, progress);
            self.postMessage({kind:'parsed', payload});
        } else if (data.kind === 'recover') {
            const payload = core.lir_worker_recover(data.text, progress);
            self.postMessage({kind:'recovered', payload}, [payload.buffer]);
        } else {
            throw new Error('Неизвестная операция импорта LIR');
        }
    } catch (error) {
        self.postMessage({kind:'error', payload:String(error?.stack || error)});
    }
};
