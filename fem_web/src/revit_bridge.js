export async function revitBridgeRequest(method, path, token, body) {
    const headers = { Accept: "application/json" };
    if (token) headers.Authorization = "Bearer " + token;
    if (body) headers["Content-Type"] = "application/json";
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 20000);
    try {
        const response = await fetch("/api/revit-bridge/sessions" + path, {
            method,
            headers,
            body: body || undefined,
            signal: controller.signal,
            cache: "no-store",
            redirect: "error",
        });
        if (response.status === 204) return "";
        const payload = await response.text();
        if (!response.ok) {
            let detail;
            try { detail = JSON.parse(payload).error; } catch {}
            throw new Error(detail ? `HTTP ${response.status} · ${detail}` : `HTTP ${response.status}`);
        }
        return payload;
    } finally {
        clearTimeout(timeout);
    }
}
