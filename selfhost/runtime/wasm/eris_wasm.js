// ErisScript browser WebAssembly loader & host runtime (no WASI).
// Works in browsers (real DOM) and Node.js (lightweight virtual DOM fallback for testing).

const decoder = new TextDecoder("utf-8");

function createVirtualDom() {
  const nodes = new Map();
  let nextId = 1;
  const roots = new Map();
  return {
    isVirtual: true,
    nodes,
    roots,
    create(tag) {
      const id = nextId++;
      nodes.set(id, { id, type: "element", tag, attrs: {}, children: [] });
      return id;
    },
    text(txt) {
      const id = nextId++;
      nodes.set(id, { id, type: "text", text: txt });
      return id;
    },
    setAttr(id, k, v) {
      const n = nodes.get(id);
      if (n && n.type === "element") n.attrs[k] = v;
    },
    append(parentId, childId) {
      const p = nodes.get(parentId);
      const c = nodes.get(childId);
      if (p && c && p.type === "element") p.children.push(c);
    },
    clear(id) {
      const n = nodes.get(id);
      if (n && n.type === "element") n.children = [];
    },
    mount(selector, rootId) {
      const root = nodes.get(rootId);
      if (root) roots.set(selector, root);
    },
  };
}

function createBrowserDom() {
  const nodes = new Map();
  let nextId = 1;
  return {
    isVirtual: false,
    nodes,
    create(tag) {
      const id = nextId++;
      const el = tag === "#fragment"
        ? document.createDocumentFragment()
        : document.createElement(tag);
      nodes.set(id, el);
      return id;
    },
    text(txt) {
      const id = nextId++;
      nodes.set(id, document.createTextNode(txt));
      return id;
    },
    setAttr(id, k, v) {
      const el = nodes.get(id);
      if (el && el.setAttribute) {
        if (k === "className") el.setAttribute("class", v);
        else el.setAttribute(k, v);
      }
    },
    append(parentId, childId) {
      const p = nodes.get(parentId);
      const c = nodes.get(childId);
      if (p && c && p.appendChild) p.appendChild(c);
    },
    clear(id) {
      const el = nodes.get(id);
      if (el && "textContent" in el) el.textContent = "";
    },
    mount(selector, rootId) {
      const target = document.querySelector(selector);
      const root = nodes.get(rootId);
      if (target && root) {
        target.textContent = "";
        target.appendChild(root);
      }
    },
  };
}

/**
 * Instantiate an ErisScript browser `.wasm` module.
 * @param {string | URL | BufferSource} source
 * @param {{ onLog?: (s: string) => void, onErr?: (s: string) => void, dom?: any }} [options]
 */
export async function loadErisWasm(source, options = {}) {
  let memory = null;
  let logBuf = "";
  let errBuf = "";

  const onLog = options.onLog || ((line) => console.log(line));
  const onErr = options.onErr || ((line) => console.error(line));
  const dom = options.dom || (typeof document !== "undefined" ? createBrowserDom() : createVirtualDom());

  const readStr = (ptr, len) => {
    if (!memory || len <= 0) return "";
    return decoder.decode(new Uint8Array(memory.buffer, ptr >>> 0, len >>> 0));
  };

  const env = {
    eris_wasm_log(ptr, len) {
      const s = readStr(ptr, len);
      logBuf += s;
      let idx;
      while ((idx = logBuf.indexOf("\n")) >= 0) {
        onLog(logBuf.slice(0, idx));
        logBuf = logBuf.slice(idx + 1);
      }
    },
    eris_wasm_err(ptr, len) {
      const s = readStr(ptr, len);
      errBuf += s;
      let idx;
      while ((idx = errBuf.indexOf("\n")) >= 0) {
        onErr(errBuf.slice(0, idx));
        errBuf = errBuf.slice(idx + 1);
      }
    },
    eris_wasm_panic(ptr, len) {
      const msg = readStr(ptr, len);
      throw new Error(`ErisScript wasm panic: ${msg}`);
    },
    eris_wasm_now_ms() {
      return Date.now();
    },
    eris_dom_create(ptr, len) {
      return dom.create(readStr(ptr, len));
    },
    eris_dom_text(ptr, len) {
      return dom.text(readStr(ptr, len));
    },
    eris_dom_set_attr(id, kp, kl, vp, vl) {
      dom.setAttr(id, readStr(kp, kl), readStr(vp, vl));
    },
    eris_dom_append(parentId, childId) {
      dom.append(parentId, childId);
    },
    eris_dom_mount(sp, sl, rootId) {
      dom.mount(readStr(sp, sl), rootId);
    },
    eris_dom_clear(id) {
      dom.clear(id);
    },
    ...(options.env || {}),
  };

  let bytes;
  if (typeof source === "string" || source instanceof URL) {
    const resp = await fetch(source);
    if (!resp.ok) throw new Error(`Failed to fetch wasm: ${resp.status}`);
    bytes = await resp.arrayBuffer();
  } else {
    bytes = source;
  }

  const { instance } = await WebAssembly.instantiate(bytes, { env });
  memory = instance.exports.memory;
  if (typeof options.onMemory === "function") {
    options.onMemory(memory);
  }

  const encoder = new TextEncoder();
  const withCBytes = (data, fn) => {
    const alloc = instance.exports.eris_wasm_alloc;
    const freeFn = instance.exports.eris_wasm_free;
    const bytesU8 = data instanceof Uint8Array ? data : new Uint8Array(data);
    if (bytesU8.length === 0) return fn(0, 0);
    const ptr = alloc(bytesU8.length);
    new Uint8Array(memory.buffer, ptr >>> 0, bytesU8.length).set(bytesU8);
    try {
      return fn(ptr, bytesU8.length);
    } finally {
      freeFn(ptr);
    }
  };

  const vfs = {
    writeFile(path, data) {
      const pBytes = encoder.encode(path);
      const dBytes = typeof data === "string" ? encoder.encode(data) : (data instanceof Uint8Array ? data : new Uint8Array(data));
      return withCBytes(pBytes, (pPtr, pLen) =>
        withCBytes(dBytes, (dPtr, dLen) =>
          instance.exports.eris_vfs_write(pPtr, pLen, dPtr, dLen)
        )
      );
    },
    readFile(path) {
      const pBytes = encoder.encode(path);
      return withCBytes(pBytes, (pPtr, pLen) => {
        const len = instance.exports.eris_vfs_read_len(pPtr, pLen);
        if (len < 0) return null;
        if (len === 0) return new Uint8Array(0);
        const ptr = instance.exports.eris_vfs_read_ptr(pPtr, pLen);
        return new Uint8Array(memory.buffer, ptr >>> 0, len >>> 0).slice();
      });
    },
    clear() {
      instance.exports.eris_vfs_clear?.();
    },
  };

  return {
    instance,
    exports: instance.exports,
    dom,
    vfs,
    run() {
      const fn = instance.exports.main;
      const rc = typeof fn === "function" ? fn() : 0;
      if (logBuf.length > 0) { onLog(logBuf); logBuf = ""; }
      if (errBuf.length > 0) { onErr(errBuf); errBuf = ""; }
      return rc;
    },
  };
}
