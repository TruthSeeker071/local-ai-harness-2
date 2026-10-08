#!/usr/bin/env node
// Builds catalog/catalog.json from catalog/curated.json.
//
// Hand-entered metadata (names, licenses, roles, quality scores with their
// sources) lives in curated.json. This script adds the numbers that must come
// from Hugging Face:
//   - file sizes and sha256 (tree API, lfs.size and lfs.oid)
//   - params_b (model API, gguf.total of the default file's repo)
//   - context_max and the KV cache cost (config.json of the original weights)
//
// Usage:
//   node scripts/build-catalog.mjs [--date YYYY-MM-DD] [--check]
//
// --date   sets the catalog's `updated` field (default: today, UTC).
// --check  builds in memory and exits 1 when catalog/catalog.json differs from
//          the fresh build (the `updated` date is ignored), 0 when it is current.
//
// Node 22+ (global fetch), no npm dependencies. Set HF_TOKEN to read gated repos.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const CURATED = path.join(ROOT, 'catalog', 'curated.json');
const OUTPUT = path.join(ROOT, 'catalog', 'catalog.json');
const HF = 'https://huggingface.co';
const SCHEMA_VERSION = 1;
const QUALITY_KEYS = ['general', 'coding', 'tool_use', 'reasoning', 'vision', 'long_context'];

// f16 KV cache: 2 bytes per element. Recurrent state is kept in f32 by llama.cpp.
const KV_ELEM_BYTES = 2;
const STATE_ELEM_BYTES = 4;

function parseArgs(argv) {
  const args = { check: false, date: new Date().toISOString().slice(0, 10) };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--check') args.check = true;
    else if (a === '--date') args.date = argv[++i];
    else if (a.startsWith('--date=')) args.date = a.slice('--date='.length);
    else throw new Error(`unknown argument: ${a}`);
  }
  if (!/^\d{4}-\d{2}-\d{2}$/.test(args.date ?? '')) throw new Error(`--date must be YYYY-MM-DD, got ${args.date}`);
  return args;
}

function headers() {
  const h = { 'User-Agent': 'local-ai-harness-catalog-builder' };
  if (process.env.HF_TOKEN) h.Authorization = `Bearer ${process.env.HF_TOKEN}`;
  return h;
}

async function getJson(url) {
  for (let attempt = 1; ; attempt++) {
    const res = await fetch(url, { headers: headers(), redirect: 'follow' });
    if (res.ok) return { ok: true, status: res.status, json: await res.json(), headers: res.headers };
    if (res.status >= 500 && attempt < 3) {
      await new Promise(r => setTimeout(r, 1000 * attempt));
      continue;
    }
    return { ok: false, status: res.status };
  }
}

// --- Hugging Face lookups (memoised per repo) ---

const treeCache = new Map();
async function repoTree(repo) {
  if (!treeCache.has(repo)) {
    treeCache.set(repo, (async () => {
      const files = new Map();
      let url = `${HF}/api/models/${repo}/tree/main?recursive=true`;
      while (url) {
        const res = await getJson(url);
        if (!res.ok) throw new Error(`tree API for ${repo}: HTTP ${res.status}`);
        for (const e of res.json) if (e.type === 'file') files.set(e.path, e);
        const link = res.headers.get('link') ?? '';
        const next = link.match(/<([^>]+)>;\s*rel="next"/);
        url = next ? next[1] : null;
      }
      return files;
    })());
  }
  return treeCache.get(repo);
}

const infoCache = new Map();
async function repoInfo(repo) {
  if (!infoCache.has(repo)) {
    infoCache.set(repo, (async () => {
      const res = await getJson(`${HF}/api/models/${repo}?expand[]=gguf&expand[]=createdAt&expand[]=gated`);
      if (!res.ok) throw new Error(`model API for ${repo}: HTTP ${res.status}`);
      return res.json;
    })());
  }
  return infoCache.get(repo);
}

async function fetchConfig(repos) {
  const tried = [];
  for (const repo of repos ?? []) {
    const res = await getJson(`${HF}/${repo}/resolve/main/config.json`);
    if (res.ok) return { repo, config: res.json, tried };
    tried.push(`${repo} (HTTP ${res.status})`);
  }
  return { repo: null, config: null, tried };
}

// --- KV cache math ---

/**
 * KvSpec and context_max from a Hugging Face config.json.
 * Full-attention layers: K+V = 2 * n_kv_heads * head_dim * 2 bytes per token.
 * Sliding-window layers go in swa_bytes_per_token with swa_window.
 * Linear-attention (Gated DeltaNet) layers hold a fixed f32 state per sequence:
 * n_v_heads * k_head_dim * v_head_dim * 4, plus conv state (kernel - 1) * conv_dim * 4,
 * conv_dim = 2 * n_k_heads * k_head_dim + n_v_heads * v_head_dim.
 * Layers that reuse an earlier layer's KV (num_kv_shared_layers, Gemma) hold none.
 */
export function kvFromConfig(config) {
  const t = config.text_config ?? config;
  const nLayers = t.num_hidden_layers;
  if (!Number.isInteger(nLayers) || nLayers <= 0) throw new Error('config has no num_hidden_layers');
  const headDim = t.head_dim ?? t.hidden_size / t.num_attention_heads;
  const kvHeads = t.num_key_value_heads ?? t.num_attention_heads;
  if (!Number.isInteger(headDim) || !Number.isInteger(kvHeads)) throw new Error('config has no usable head_dim / num_key_value_heads');

  let types = t.layer_types;
  if (!Array.isArray(types)) {
    if (t.full_attention_interval) {
      types = Array.from({ length: nLayers }, (_, i) =>
        (i + 1) % t.full_attention_interval === 0 ? 'full_attention' : 'linear_attention');
    } else {
      types = Array(nLayers).fill('full_attention');
    }
  }
  if (types.length !== nLayers) throw new Error(`layer_types has ${types.length} entries for ${nLayers} layers`);

  const kvLayers = nLayers - (t.num_kv_shared_layers ?? 0);
  const fullHeads = t.num_global_key_value_heads ?? kvHeads;
  const fullDim = t.global_head_dim ?? headDim;
  const kv = { bytes_per_token: 0, swa_bytes_per_token: 0, swa_window: 0, state_bytes_per_seq: 0 };
  const counts = { full: 0, sliding: 0, linear: 0, shared: nLayers - kvLayers };

  for (let i = 0; i < nLayers; i++) {
    const type = types[i];
    if (type === 'linear_attention') {
      const nv = t.linear_num_value_heads, nk = t.linear_num_key_heads;
      const dk = t.linear_key_head_dim, dv = t.linear_value_head_dim, kernel = t.linear_conv_kernel_dim;
      if (![nv, nk, dk, dv, kernel].every(Number.isInteger)) throw new Error('linear_attention layer without linear_* sizes');
      const convDim = 2 * nk * dk + nv * dv;
      kv.state_bytes_per_seq += nv * dk * dv * STATE_ELEM_BYTES + (kernel - 1) * convDim * STATE_ELEM_BYTES;
      counts.linear++;
      continue;
    }
    if (i >= kvLayers) continue;
    if (type === 'full_attention') {
      kv.bytes_per_token += 2 * fullHeads * fullDim * KV_ELEM_BYTES;
      counts.full++;
    } else if (type === 'sliding_attention') {
      if (!Number.isInteger(t.sliding_window) || t.sliding_window <= 0) throw new Error('sliding_attention layer without sliding_window');
      kv.swa_bytes_per_token += 2 * kvHeads * headDim * KV_ELEM_BYTES;
      kv.swa_window = t.sliding_window;
      counts.sliding++;
    } else {
      throw new Error(`unknown layer type "${type}"`);
    }
  }
  return { kv, context_max: t.max_position_embeddings, counts };
}

// --- build ---

function round(x, digits) {
  const f = 10 ** digits;
  return Math.round(x * f) / f;
}

async function resolveFile(spec, paramsTotal) {
  const tree = await repoTree(spec.hf_repo);
  const e = tree.get(spec.hf_file);
  if (!e) throw new Error(`${spec.hf_repo} has no file ${spec.hf_file}`);
  const size = e.lfs?.size ?? e.size;
  if (!(size > 0)) throw new Error(`${spec.hf_repo}/${spec.hf_file}: no size`);
  const out = { quant: spec.quant };
  out.bits = spec.bits ?? (paramsTotal ? round((size * 8) / paramsTotal, 2) : 16);
  out.size_bytes = size;
  out.hf_repo = spec.hf_repo;
  out.hf_file = spec.hf_file;
  if (e.lfs?.oid) out.sha256 = e.lfs.oid;
  return out;
}

async function buildModel(m) {
  const sources = [];
  const notes = [];
  if (!m.files?.length) throw new Error(`${m.id}: no files`);

  // params: GGUF parameter count of the default file's repo (text model; the
  // vision encoder ships separately in the mmproj file).
  const defRepo = m.files[0].hf_repo;
  let paramsTotal;
  if (m.params_b != null) {
    paramsTotal = m.params_b * 1e9;
    notes.push(`params_b ${m.params_b}: entered by hand in catalog/curated.json`);
  } else {
    const info = await repoInfo(defRepo);
    paramsTotal = info.gguf?.total;
    if (!paramsTotal) throw new Error(`${m.id}: ${defRepo} reports no gguf.total; set params_b in curated.json`);
    sources.push(`params_b: parameters in the GGUF weights (gguf.total; a vision encoder ships separately in mmproj) ${HF}/api/models/${defRepo}`);
  }

  const files = [];
  for (const f of m.files) files.push(await resolveFile(f, paramsTotal));
  const fileRepos = [...new Set([...m.files, ...(m.mmproj ? [m.mmproj] : [])].map(f => f.hf_repo))];
  for (const r of fileRepos) sources.push(`file sizes and sha256: ${HF}/api/models/${r}/tree/main`);
  if (files.some(f => m.files.find(s => s.hf_file === f.hf_file).bits == null)) {
    notes.push('bits: effective bits per weight = file size * 8 / params');
  }
  const mmproj = m.mmproj ? await resolveFile({ ...m.mmproj, bits: m.mmproj.bits ?? 16 }, null) : null;

  // KV cache and context from config.json.
  const { repo: cfgRepo, config, tried } = await fetchConfig(m.config_repos);
  let kv, contextMax;
  if (config) {
    const r = kvFromConfig(config);
    kv = r.kv;
    contextMax = m.context_max ?? r.context_max;
    sources.push(`context_max and kv: ${HF}/${cfgRepo}/blob/main/config.json (${r.counts.full} full-attention, ${r.counts.sliding} sliding-window, ${r.counts.linear} linear-attention layers${r.counts.shared ? `, ${r.counts.shared} reuse earlier KV` : ''})`);
    if (tried.length) notes.push(`config.json not readable from ${tried.join(', ')}; used ${cfgRepo}`);
    if (m.context_max != null) notes.push(`context_max ${m.context_max}: entered by hand in catalog/curated.json`);
  } else if (m.kv && m.context_max) {
    kv = { bytes_per_token: 0, swa_bytes_per_token: 0, swa_window: 0, state_bytes_per_seq: 0, ...m.kv };
    contextMax = m.context_max;
    notes.push(`config.json not readable from ${tried.join(', ')}; kv and context_max are the values entered in catalog/curated.json`);
  } else {
    throw new Error(`${m.id}: no readable config.json (${tried.join(', ')}) and no kv/context_max in curated.json`);
  }
  if (!Number.isInteger(contextMax) || contextMax <= 0) throw new Error(`${m.id}: bad context_max ${contextMax}`);

  // Release date: hand-entered, else the creation date of the original repo.
  let released = m.released ?? null;
  if (!released && cfgRepo) {
    const info = await repoInfo(cfgRepo);
    if (info.createdAt) {
      released = info.createdAt.slice(0, 10);
      notes.push(`released: Hugging Face creation date of ${cfgRepo}`);
    }
  }

  const quality = {};
  for (const k of QUALITY_KEYS) {
    const q = m.quality?.[k];
    if (!q || typeof q.value !== 'number' || q.value < 0 || q.value > 100 || !q.source) {
      throw new Error(`${m.id}: quality.${k} needs a value in 0..=100 and a source`);
    }
    quality[k] = q.value;
    sources.push(`quality.${k} ${q.value}: ${q.source}`);
  }

  const entry = {
    id: m.id,
    name: m.name,
    family: m.family,
    vendor: m.vendor,
    params_b: round(paramsTotal / 1e9, 2),
  };
  if (m.active_params_b != null) entry.active_params_b = m.active_params_b;
  entry.context_max = contextMax;
  entry.kv = kv;
  entry.capabilities = m.capabilities;
  entry.quality = quality;
  entry.license = m.license;
  entry.files = files;
  if (mmproj) entry.mmproj = mmproj;
  entry.roles = m.roles ?? [];
  entry.curated = !!m.curated;
  entry.thinking_toggle = !!m.thinking_toggle;
  if (released) entry.released = released;
  entry.sources = [...sources, ...notes, ...(m.sources ?? [])];
  return entry;
}

export async function build(curated, date) {
  const ids = new Set();
  for (const m of curated.models) {
    if (ids.has(m.id)) throw new Error(`duplicate id ${m.id}`);
    ids.add(m.id);
  }
  const models = await Promise.all(curated.models.map(m => buildModel(m).catch(e => {
    throw new Error(`${m.id}: ${e.message}`);
  })));
  models.sort((a, b) => a.params_b - b.params_b || a.id.localeCompare(b.id));
  return { schema_version: SCHEMA_VERSION, updated: date, models };
}

function serialize(catalog) {
  return JSON.stringify(catalog, null, 2) + '\n';
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const curated = JSON.parse(fs.readFileSync(CURATED, 'utf8'));
  const catalog = await build(curated, args.date);

  if (args.check) {
    let current = null;
    try {
      current = JSON.parse(fs.readFileSync(OUTPUT, 'utf8'));
    } catch (e) {
      console.error(`catalog.json is missing or not JSON: ${e.message}`);
      process.exit(1);
    }
    const strip = c => serialize({ ...c, updated: '' });
    if (strip(current) !== strip(catalog)) {
      console.error('catalog/catalog.json is stale: run node scripts/build-catalog.mjs');
      process.exit(1);
    }
    console.log(`catalog/catalog.json is current (${catalog.models.length} models)`);
    return;
  }

  fs.writeFileSync(OUTPUT, serialize(catalog));
  console.log(`wrote ${path.relative(ROOT, OUTPUT)}: ${catalog.models.length} models, updated ${catalog.updated}`);
  for (const m of catalog.models) {
    const f = m.files[0];
    console.log(`  ${m.id.padEnd(18)} ${String(m.params_b).padStart(7)}B  ${f.quant} ${(f.size_bytes / 2 ** 30).toFixed(2)} GiB  kv/token ${m.kv.bytes_per_token} swa ${m.kv.swa_bytes_per_token}x${m.kv.swa_window} state ${m.kv.state_bytes_per_seq}  ctx ${m.context_max}`);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(e => {
    console.error(e.message);
    process.exit(2);
  });
}
