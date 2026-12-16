//! Bundled strict-CSP Browser Web Studios served directly from the Rust binary:
//! - `/studio/v1` (and `/`): Interactive Photato/Russet `/v1` GPU Web Studio
//! - `/studio/v2`: Local Adobe Photoshop API `/v2` Workbench Studio
//!
//! Zero external CDN requests; locked down with strict Content-Security-Policy,
//! `X-Content-Type-Options: nosniff`, and `Referrer-Policy: no-referrer`.

use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

pub const STRICT_CSP: &str = "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

fn html_response(body: &'static str) -> Response {
    let mut resp = (StatusCode::OK, body).into_response();
    let h = resp.headers_mut();
    h.insert(
        "content-type",
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(
        "content-security-policy",
        HeaderValue::from_static(STRICT_CSP),
    );
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("cache-control", HeaderValue::from_static("no-store"));
    resp
}

pub async fn serve_v1_studio() -> Response {
    html_response(V1_STUDIO_HTML)
}

pub async fn serve_v2_studio() -> Response {
    html_response(V2_STUDIO_HTML)
}

const V1_STUDIO_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Russet — Photato on Rust /v1 Web Studio</title>
<style>
  :root { color-scheme: dark; --bg:#18181b; --panel:#222226; --border:#33333a; --accent:#2680eb; --text:#e8e8ee; --muted:#9a9aa6; }
  * { box-sizing: border-box; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; }
  body { margin:0; background:var(--bg); color:var(--text); display:grid; grid-template-rows:46px 1fr; height:100vh; }
  header { background:#1f1f23; border-bottom:1px solid var(--border); display:flex; align-items:center; gap:12px; padding:0 16px; font-size:13px; }
  header strong { color:#fff; letter-spacing:0.3px; }
  header a { color:#7ab8ff; text-decoration:none; margin-left:auto; }
  main { display:grid; grid-template-columns:280px 1fr 280px; overflow:hidden; }
  aside { background:var(--panel); border-right:1px solid var(--border); padding:12px; overflow:auto; display:flex; flex-direction:column; gap:10px; }
  aside.right { border-right:none; border-left:1px solid var(--border); }
  .viewport { display:flex; align-items:center; justify-content:center; background:repeating-conic-gradient(#26262b 0% 25%, #1e1e22 0% 50%) 50% / 20px 20px; overflow:auto; padding:24px; }
  #canvasPreview { max-width:100%; max-height:100%; box-shadow:0 12px 38px rgba(0,0,0,.55); border:1px solid #3c3c44; }
  h3 { margin:4px 0; font-size:11px; text-transform:uppercase; color:var(--muted); letter-spacing:.08em; }
  input, button, select { background:#2c2c32; color:var(--text); border:1px solid #3f3f48; border-radius:4px; padding:6px 8px; font-size:12px; }
  button { cursor:pointer; }
  button:hover { background:#373740; border-color:#565664; }
  button.primary { background:var(--accent); border-color:var(--accent); color:#fff; font-weight:600; }
  .grid2 { display:grid; grid-template-columns:1fr 1fr; gap:6px; }
  .layer { padding:6px 8px; border-radius:4px; background:#2a2a30; font-size:12px; display:flex; justify-content:space-between; }
  #log { font-family:ui-monospace, monospace; font-size:11px; color:#a4e4b8; background:#141418; padding:8px; border-radius:4px; min-height:90px; white-space:pre-wrap; overflow:auto; }
</style>
</head>
<body>
<header>
  <strong>RUSSET /v1 WEB STUDIO</strong>
  <span id="gpuBadge" style="color:#8cd3ff">Connecting...</span>
  <input id="token" type="password" placeholder="Session Bearer Token" style="width:240px">
  <button class="primary" onclick="connect()">Connect</button>
  <a href="/studio/v2">Open Adobe /v2 Studio &rarr;</a>
</header>
<main>
  <aside>
    <h3>Document</h3>
    <div class="grid2">
      <button class="primary" onclick="newDoc()">New 800x600</button>
      <button onclick="document.getElementById('fileIn').click()">Import Image</button>
    </div>
    <input id="fileIn" type="file" accept=".png,.jpg,.jpeg,.webp,.tif,.tiff,.psd,.psb,.exr,.photato" style="display:none" onchange="importFile(this)">
    <div class="grid2">
      <button onclick="runCmd('undo')">Undo</button>
      <button onclick="runCmd('redo')">Redo</button>
    </div>
    <h3>GPU Adjustments</h3>
    <div class="grid2">
      <button onclick="runCmd('invert')">Invert</button>
      <button onclick="runCmd('black_white')">Black &amp; White</button>
      <button onclick="runCmd('vibrance',{vibrance:40,saturation:15})">Vibrance +40</button>
      <button onclick="runCmd('photo_filter',{r:236,g:138,b:0,density:25,preserveLuminosity:true})">Warming 85</button>
      <button onclick="runCmd('levels',{inputBlack:15,inputWhite:240,gamma:1.15})">Auto Punch</button>
      <button onclick="runCmd('equalize')">Equalize</button>
    </div>
    <h3>GPU Filters &amp; Distort</h3>
    <div class="grid2">
      <button onclick="runCmd('gaussian_blur',{radius:6})">Gaussian 6px</button>
      <button onclick="runCmd('unsharp_mask',{amount:150,radius:2,threshold:0})">Unsharp Mask</button>
      <button onclick="runCmd('high_pass',{radius:8})">High Pass</button>
      <button onclick="runCmd('motion_blur',{angle:30,distance:24})">Motion 30&deg;</button>
      <button onclick="runCmd('surface_blur',{radius:5,threshold:25})">Surface Blur</button>
      <button onclick="runCmd('mosaic',{cellSize:16})">Mosaic 16px</button>
      <button onclick="runCmd('twirl',{angle:90})">Twirl 90&deg;</button>
      <button onclick="runCmd('spherize',{amount:75,mode:'horizontal'})">Spherize</button>
    </div>
    <h3>Export</h3>
    <div class="grid2">
      <button onclick="downloadExt('png')">PNG</button>
      <button onclick="downloadExt('psd')">Layered PSD</button>
      <button onclick="downloadExt('psb')">Large PSB</button>
      <button onclick="downloadExt('photato')">.photato</button>
    </div>
  </aside>
  <section class="viewport">
    <img id="canvasPreview" alt="Live GPU Canvas Preview">
  </section>
  <aside class="right">
    <h3>Layers</h3>
    <div class="grid2">
      <button onclick="runCmd('duplicate_layer')">Duplicate</button>
      <button onclick="runCmd('flatten_image')">Flatten</button>
    </div>
    <div id="layersList"></div>
    <h3>Activity Log</h3>
    <div id="log">Enter session token and click Connect.</div>
  </aside>
</main>
<script>
let docId = null;
const hdrs = () => ({ 'Authorization': 'Bearer ' + document.getElementById('token').value.trim(), 'Content-Type': 'application/json', 'X-Photato-Engine-Mode': 'photoshop2026Calibrated' });
const log = (m) => { const el = document.getElementById('log'); el.textContent = m + '\n' + el.textContent; };

async function connect() {
  const r = await fetch('/v1/capabilities', { headers: hdrs() });
  const j = await r.json();
  if (!r.ok) return log('Auth failed: ' + JSON.stringify(j));
  document.getElementById('gpuBadge').textContent = j.computeBackend.kind + ' — ' + j.computeBackend.deviceName;
  log('Connected! ' + j.commands.length + ' interactive commands ready.');
}

async function newDoc() {
  const r = await fetch('/v1/documents', { method:'POST', headers: hdrs(), body: JSON.stringify({ name:'StudioCanvas', width:800, height:600, background:[42,96,184,255] }) });
  const j = await r.json();
  if (!r.ok) return log('Create failed: ' + JSON.stringify(j));
  docId = j.id;
  log('Created document ' + docId);
  await refresh();
}

async function importFile(input) {
  const f = input.files[0]; if (!f) return;
  const buf = await f.arrayBuffer();
  const b64 = btoa(String.fromCharCode(...new Uint8Array(buf)));
  const r = await fetch('/v1/documents/import', { method:'POST', headers: hdrs(), body: JSON.stringify({ name: f.name, contentBase64: b64 }) });
  const j = await r.json();
  if (!r.ok) return log('Import failed: ' + JSON.stringify(j));
  docId = j.id;
  log('Imported ' + f.name + ' (' + j.width + 'x' + j.height + ')');
  await refresh();
}

async function runCmd(command, params={}) {
  if (!docId) return log('Create or import a document first.');
  const t0 = performance.now();
  const r = await fetch('/v1/documents/' + docId + '/commands', { method:'POST', headers: hdrs(), body: JSON.stringify({ command, params }) });
  const j = await r.json();
  log(command + ' (' + (performance.now()-t0).toFixed(1) + 'ms) rev=' + j.revision + ' [' + j.backend + ']');
  await refresh();
}

async function refresh() {
  if (!docId) return;
  const r = await fetch('/v1/documents/' + docId, { headers: hdrs() });
  const d = await r.json();
  const list = document.getElementById('layersList');
  list.innerHTML = '';
  for (const l of (d.layers || []).slice().reverse()) {
    const div = document.createElement('div');
    div.className = 'layer';
    div.textContent = l.name + ' (' + l.blendMode + ' ' + Math.round(l.opacity*100) + '%)';
    list.appendChild(div);
  }
  const imgResp = await fetch('/v1/documents/' + docId + '/file.png', { headers: { 'Authorization': hdrs().Authorization } });
  if (imgResp.ok) {
    const blob = await imgResp.blob();
    document.getElementById('canvasPreview').src = URL.createObjectURL(blob);
  }
}

async function downloadExt(ext) {
  if (!docId) return;
  const r = await fetch('/v1/documents/' + docId + '/file.' + ext, { headers: { 'Authorization': hdrs().Authorization } });
  const blob = await r.blob();
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = 'russet-export.' + ext;
  a.click();
}
</script>
</body>
</html>"#;

const V2_STUDIO_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Russet — Local Adobe Photoshop API /v2 Studio</title>
<style>
  :root { color-scheme: dark; --bg:#141519; --panel:#1d1f26; --border:#2e323d; --accent:#2680eb; --text:#e8eaf0; }
  * { box-sizing: border-box; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; }
  body { margin:0; background:var(--bg); color:var(--text); display:grid; grid-template-rows:46px 1fr; height:100vh; }
  header { background:#191b22; border-bottom:1px solid var(--border); display:flex; align-items:center; gap:12px; padding:0 16px; font-size:13px; }
  header a { color:#7ab8ff; text-decoration:none; margin-left:auto; }
  main { display:grid; grid-template-columns:380px 1fr; overflow:hidden; }
  aside { background:var(--panel); border-right:1px solid var(--border); padding:14px; display:flex; flex-direction:column; gap:10px; overflow:auto; }
  textarea, input, select, button { background:#272a34; color:var(--text); border:1px solid #3c4150; border-radius:4px; padding:7px 9px; font-size:12px; }
  textarea { font-family:ui-monospace, monospace; min-height:220px; }
  button.primary { background:var(--accent); border-color:var(--accent); color:#fff; font-weight:600; cursor:pointer; }
  section { padding:18px; overflow:auto; display:flex; flex-direction:column; gap:12px; }
  pre { background:#0f1014; border:1px solid var(--border); padding:12px; border-radius:6px; font-size:12px; overflow:auto; }
  #outImg { max-width:100%; max-height:420px; object-fit:contain; border:1px solid var(--border); display:none; }
</style>
</head>
<body>
<header>
  <strong>RUSSET LOCAL ADOBE /v2 API STUDIO</strong>
  <input id="token" type="password" placeholder="Session Bearer Token" style="width:240px">
  <a href="/studio/v1">&larr; Back to /v1 Web Studio</a>
</header>
<main>
  <aside>
    <label>Route</label>
    <select id="route">
      <option value="/v2/create-composite">POST /v2/create-composite</option>
      <option value="/v2/execute-actions">POST /v2/execute-actions</option>
      <option value="/v2/edit">POST /v2/edit</option>
      <option value="/v2/remove-background">POST /v2/remove-background</option>
      <option value="/v2/mask">POST /v2/mask</option>
      <option value="/v2/generate-manifest">POST /v2/generate-manifest</option>
      <option value="/v2/create-artboard">POST /v2/create-artboard</option>
    </select>
    <label>JSON Payload</label>
    <textarea id="payload">{
  "width": 512,
  "height": 320,
  "layers": [
    { "name": "Sky", "solidColor": [32, 86, 178, 255], "opacity": 1.0 },
    { "name": "Warm Glow", "solidColor": [244, 152, 42, 255], "opacity": 0.5, "blendMode": "screen" }
  ],
  "outputs": [{ "mediaType": "image/png", "embedded": true }]
}</textarea>
    <button class="primary" onclick="submitJob()">Submit Local /v2 Job</button>
  </aside>
  <section>
    <img id="outImg" alt="Job Output Preview">
    <pre id="outJson">Submit any Adobe /v2 job above — runs 100% locally on your GPU with zero cloud fees.</pre>
  </section>
</main>
<script>
async function submitJob() {
  const token = document.getElementById('token').value.trim();
  const route = document.getElementById('route').value;
  const body = document.getElementById('payload').value;
  const r = await fetch(route, { method:'POST', headers: { 'Authorization':'Bearer ' + token, 'Content-Type':'application/json' }, body });
  const j = await r.json();
  document.getElementById('outJson').textContent = JSON.stringify(j, null, 2);
  if (!j.jobId) return;
  for (let i = 0; i < 40; i++) {
    await new Promise(res => setTimeout(res, 60));
    const sr = await fetch('/v2/status/' + j.jobId, { headers: { 'Authorization':'Bearer ' + token } });
    const sj = await sr.json();
    document.getElementById('outJson').textContent = JSON.stringify(sj, null, 2);
    if (sj.status === 'succeeded' || sj.status === 'failed') {
      const out = sj.result && sj.result.outputs && sj.result.outputs[0];
      const img = document.getElementById('outImg');
      if (out && out.mediaType && out.mediaType.startsWith('image/') && out.destination && out.destination.content) {
        img.src = 'data:' + out.mediaType + ';base64,' + out.destination.content;
        img.style.display = 'block';
      } else {
        img.style.display = 'none';
      }
      break;
    }
  }
}
</script>
</body>
</html>"#;
