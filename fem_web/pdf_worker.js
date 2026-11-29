// A single isolated rasterizer; the UI owns the bounded tile cache.
let core;
self.onmessage = async ({data}) => {
    try {
        if (!core) {
            core = await import('./pkg/slab_contours_web.js');
            await core.default();
        }
        if (data.kind === 'vector') {
            const vector = core.pdf_worker_vector(data.source, data.page);
            self.postMessage({vector}, [vector.buffer]);
            return;
        }
        if (data.source) core.pdf_worker_open(data.source);
        const rgba = core.pdf_worker_render(data.page, data.level, data.x, data.y);
        self.postMessage({rgba}, [rgba.buffer]);
    } catch (error) {
        self.postMessage({error: String(error)});
    }
};
