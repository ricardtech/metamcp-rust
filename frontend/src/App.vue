<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import {
  Activity,
  Check,
  CheckCircle2,
  Copy,
  Cpu,
  Download,
  FlaskConical,
  FolderKanban,
  KeyRound,
  LogOut,
  Moon,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  ScrollText,
  Search,
  Server,
  ShieldCheck,
  Sun,
  Trash2,
  Wrench,
  X,
  XCircle,
} from "lucide-vue-next";

interface ServerStatus {
  id: string;
  name: string;
  namespace: string;
  url: string;
  transport: string;
  enabled: boolean;
  timeout_ms: number;
  healthy: boolean;
  consecutive_failures: number;
  tools_count: number;
  last_error?: string;
  has_bearer?: boolean;
  has_oauth?: boolean;
  header_keys?: string[];
}

interface ServerTestResult {
  ok: boolean;
  latency_ms: number;
  tools_count: number;
  tools: string[];
  error?: string;
}

interface CachedTool {
  server_id: string;
  namespace: string;
  original_name: string;
  name: string;
  description?: string;
  inputSchema: Record<string, unknown>;
  enabled: boolean;
}

interface NamespaceServerItem {
  server_id: string;
  server_name: string;
  status: string;
}

interface NamespaceSummary {
  id: string;
  name: string;
  description?: string;
  servers: NamespaceServerItem[];
}

interface ApiKeyInfo {
  id: string;
  name: string;
  key_prefix: string;
  is_active: boolean;
  created_at: string;
}

interface CallLogEntry {
  id: number;
  timestamp: string;
  server_name: string;
  tool_name: string;
  latency_ms: number;
  ok: boolean;
  error?: string;
}

type TabId = "servers" | "tools" | "namespaces" | "keys" | "logs";

const activeTab = ref<TabId>("servers");
const isDark = ref(
  localStorage.getItem("metamcp_theme")
    ? localStorage.getItem("metamcp_theme") === "dark"
    : window.matchMedia("(prefers-color-scheme: dark)").matches
);

const servers = ref<ServerStatus[]>([]);
const tools = ref<CachedTool[]>([]);
const namespacesList = ref<NamespaceSummary[]>([]);
const apiKeys = ref<ApiKeyInfo[]>([]);
const callLogs = ref<CallLogEntry[]>([]);
const health = ref({
  serversTotal: 0,
  serversHealthy: 0,
  toolsTotal: 0,
  uptime: 0,
  version: "1.2.0",
});

const loading = ref(false);
const needsAuth = ref(false);
const authError = ref("");
const token = ref(localStorage.getItem("metamcp_token") || "");
const loginEmail = ref("");
const loginPassword = ref("");
const loginLoading = ref(false);
const showTokenLogin = ref(false);

const searchQuery = ref("");
const selectedNamespace = ref("all");

// Test server state
const testingServerId = ref<string | null>(null);
const testResults = ref<Record<string, ServerTestResult>>({});

// Add / Edit server modal
const showServerModal = ref(false);
const editingServerId = ref<string | null>(null);
const serverForm = ref({
  name: "",
  namespace: "",
  url: "",
  transport: "streamable_http",
  auth_header: "",
  headersText: "",
  clear_auth: false,
  clear_headers: false,
  timeout_ms: 15000,
});
const serverFormError = ref("");

// Tool Playground modal
const playgroundTool = ref<CachedTool | null>(null);
const playgroundArgs = ref("{}");
const playgroundRunning = ref(false);
const playgroundResult = ref<{ ok: boolean; latency_ms: number; data: string } | null>(null);

// Namespace modal
const showNsModal = ref(false);
const nsForm = ref({ name: "", description: "" });
const nsError = ref("");

// Install MCP Server modal (Import JSON + Presets)
const showInstallModal = ref(false);
const installJson = ref(
  JSON.stringify(
    {
      mcpServers: {
        context7: {
          url: "https://mcp.context7.com/mcp",
        },
      },
    },
    null,
    2
  )
);
const installBusy = ref(false);
const installResult = ref<{ installed: string[]; skipped: { name: string; reason: string }[]; error?: string } | null>(null);

const installPresets = [
  {
    label: "Context7 Docs",
    json: { mcpServers: { context7: { url: "https://mcp.context7.com/mcp" } } },
  },
  {
    label: "GitHub MCP",
    json: { mcpServers: { github: { url: "https://api.githubcopilot.com/mcp/", headers: { Authorization: "Bearer <SEU_TOKEN_GITHUB>" } } } },
  },
  {
    label: "Gemini API Docs",
    json: { mcpServers: { "gemini-api-docs": { url: "https://gemini-api-docs-mcp.dev" } } },
  },
  {
    label: "Dozzle Logs",
    json: { mcpServers: { dozzle: { url: "https://mcp.dozzle.dev/mcp", headers: { Authorization: "Bearer <SEU_TOKEN>" } } } },
  },
];

function applyInstallPreset(presetJson: Record<string, unknown>) {
  installJson.value = JSON.stringify(presetJson, null, 2);
  installResult.value = null;
}

async function submitInstallJson() {
  installBusy.value = true;
  installResult.value = null;
  try {
    let parsed: Record<string, unknown>;
    try {
      parsed = JSON.parse(installJson.value);
    } catch {
      installResult.value = { installed: [], skipped: [], error: "JSON inválido. Verifique a sintaxe." };
      return;
    }
    const res = await apiFetch("/api/servers/import", {
      method: "POST",
      body: JSON.stringify(parsed),
    });
    const data = await res.json().catch(() => ({}));
    if (!res.ok) {
      installResult.value = { installed: [], skipped: [], error: data.error || "Falha ao instalar." };
      return;
    }
    installResult.value = {
      installed: data.installed || [],
      skipped: data.skipped || [],
    };
    await loadAll();
  } finally {
    installBusy.value = false;
  }
}

// Install in Client generator
const installClient = ref<"antigravity" | "claude-cli" | "cursor" | "vscode" | "windsurf" | "opencode">("antigravity");
const installEndpointSlug = ref("");

function clientInstallSnippet(client: string, endpointSlug?: string) {
  const url = endpointSlug
    ? `${originUrl.value}/metamcp/${endpointSlug}/mcp`
    : `${originUrl.value}/mcp`;
  if (client === "claude-cli") {
    return `claude mcp add --transport http metamcp "${url}" --header "Authorization: Bearer <SUA_API_KEY>"`;
  }
  if (client === "opencode") {
    return JSON.stringify(
      {
        mcp: {
          metamcp: {
            type: "remote",
            url,
            headers: { Authorization: "Bearer <SUA_API_KEY>" },
          },
        },
      },
      null,
      2
    );
  }
  if (client === "vscode") {
    return JSON.stringify(
      {
        servers: {
          metamcp: {
            type: "http",
            url,
            headers: { Authorization: "Bearer <SUA_API_KEY>" },
          },
        },
      },
      null,
      2
    );
  }
  return JSON.stringify(
    {
      mcpServers: {
        metamcp: {
          url,
          headers: { Authorization: "Bearer <SUA_API_KEY>" },
        },
      },
    },
    null,
    2
  );
}

function vscodeInstallDeepLink(endpointSlug?: string) {
  const url = endpointSlug
    ? `${originUrl.value}/metamcp/${endpointSlug}/mcp`
    : `${originUrl.value}/mcp`;
  const payload = JSON.stringify({ name: endpointSlug ? `metamcp-${endpointSlug}` : "metamcp", type: "http", url });
  return `vscode:mcp/install?${encodeURIComponent(payload)}`;
}

// API Key modal
const newKeyName = ref("");
const createdKeySecret = ref("");
const copiedText = ref("");

function applyTheme(dark: boolean) {
  document.documentElement.classList.toggle("dark", dark);
  localStorage.setItem("metamcp_theme", dark ? "dark" : "light");
}

watch(isDark, applyTheme, { immediate: true });

function toggleTheme() {
  isDark.value = !isDark.value;
}

async function copyText(text: string) {
  await navigator.clipboard.writeText(text);
  copiedText.value = text;
  setTimeout(() => {
    if (copiedText.value === text) copiedText.value = "";
  }, 1800);
}

async function apiFetch(path: string, init: RequestInit = {}) {
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    ...(token.value ? { "x-mcp-token": token.value } : {}),
  };
  return fetch(path, { ...init, headers });
}

async function loadAll() {
  loading.value = true;
  authError.value = "";
  try {
    const healthRes = await fetch("/health");
    if (healthRes.ok) {
      health.value = await healthRes.json();
    }

    const [srvRes, toolsRes, nsRes, keysRes, logsRes] = await Promise.all([
      apiFetch("/api/servers"),
      apiFetch("/api/tools"),
      apiFetch("/api/namespaces"),
      apiFetch("/api/keys"),
      apiFetch("/api/logs"),
    ]);

    if (srvRes.status === 401 || toolsRes.status === 401) {
      needsAuth.value = true;
      if (token.value) {
        authError.value = "Sessão ou chave API inválida/expirada.";
      }
      return;
    }

    needsAuth.value = false;
    if (srvRes.ok) servers.value = await srvRes.json();
    if (toolsRes.ok) tools.value = await toolsRes.json();
    if (nsRes.ok) namespacesList.value = await nsRes.json();
    if (keysRes.ok) apiKeys.value = await keysRes.json();
    if (logsRes.ok) callLogs.value = await logsRes.json();
  } finally {
    loading.value = false;
  }
}

async function submitLogin() {
  authError.value = "";
  loginLoading.value = true;
  try {
    const res = await fetch("/api/auth/login", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ email: loginEmail.value, password: loginPassword.value }),
    });
    const data = await res.json().catch(() => ({}));
    if (!res.ok || !data.token) {
      authError.value = data.error || "E-mail ou senha incorretos.";
      return;
    }
    localStorage.setItem("metamcp_token", data.token);
    token.value = data.token;
    loginPassword.value = "";
    await loadAll();
  } finally {
    loginLoading.value = false;
  }
}

function submitToken() {
  localStorage.setItem("metamcp_token", token.value.trim());
  token.value = token.value.trim();
  loadAll();
}

function logout() {
  localStorage.removeItem("metamcp_token");
  token.value = "";
  servers.value = [];
  tools.value = [];
  needsAuth.value = true;
}

async function toggleServer(srv: ServerStatus) {
  await apiFetch(`/api/servers/${encodeURIComponent(srv.id)}/toggle`, {
    method: "POST",
    body: JSON.stringify({ enabled: !srv.enabled }),
  });
  await loadAll();
}

async function deleteServer(srv: ServerStatus) {
  await apiFetch(`/api/servers/${encodeURIComponent(srv.id)}`, {
    method: "DELETE",
  });
  await loadAll();
}

async function testServer(srv: ServerStatus) {
  testingServerId.value = srv.id;
  try {
    const res = await apiFetch(`/api/servers/${encodeURIComponent(srv.id)}/test`, {
      method: "POST",
    });
    const data: ServerTestResult = await res.json();
    testResults.value = { ...testResults.value, [srv.id]: data };
  } finally {
    testingServerId.value = null;
  }
}

function openAddModal() {
  editingServerId.value = null;
  serverFormError.value = "";
  serverForm.value = {
    name: "",
    namespace: "",
    url: "",
    transport: "streamable_http",
    auth_header: "",
    headersText: "",
    clear_auth: false,
    clear_headers: false,
    timeout_ms: 15000,
  };
  showServerModal.value = true;
}

function openEditModal(srv: ServerStatus) {
  editingServerId.value = srv.id;
  serverFormError.value = "";
  serverForm.value = {
    name: srv.name,
    namespace: srv.namespace,
    url: srv.url,
    transport: srv.transport || "streamable_http",
    auth_header: "",
    headersText: "",
    clear_auth: false,
    clear_headers: false,
    timeout_ms: srv.timeout_ms || 15000,
  };
  showServerModal.value = true;
}

function parseHeadersText(raw: string): Record<string, string> | null {
  const trimmed = raw.trim();
  if (!trimmed) return {};
  if (trimmed.startsWith("{")) {
    const parsed = JSON.parse(trimmed);
    const out: Record<string, string> = {};
    for (const [k, v] of Object.entries(parsed)) {
      if (k.trim() && v !== undefined && v !== null) out[k.trim()] = String(v);
    }
    return out;
  }
  const out: Record<string, string> = {};
  for (const line of trimmed.split("\n")) {
    const idx = line.indexOf(":");
    if (idx > 0) {
      const k = line.slice(0, idx).trim();
      const v = line.slice(idx + 1).trim();
      if (k && v) out[k] = v;
    }
  }
  return out;
}

async function saveServer() {
  serverFormError.value = "";
  if (!serverForm.value.name.trim() || !serverForm.value.url.trim()) {
    serverFormError.value = "Nome e URL são obrigatórios.";
    return;
  }
  let parsedHeaders: Record<string, string> = {};
  try {
    parsedHeaders = parseHeadersText(serverForm.value.headersText) || {};
  } catch {
    serverFormError.value = "Headers inválidos. Use JSON {\"Chave\": \"Valor\"} ou linhas Chave: Valor.";
    return;
  }

  if (editingServerId.value) {
    const res = await apiFetch(`/api/servers/${encodeURIComponent(editingServerId.value)}`, {
      method: "PUT",
      body: JSON.stringify({
        name: serverForm.value.name.trim(),
        namespace: serverForm.value.namespace.trim() || null,
        url: serverForm.value.url.trim(),
        transport: serverForm.value.transport,
        auth_header: serverForm.value.auth_header.trim() || null,
        headers: Object.keys(parsedHeaders).length ? parsedHeaders : null,
        clear_auth: serverForm.value.clear_auth,
        clear_headers: serverForm.value.clear_headers,
        timeout_ms: Number(serverForm.value.timeout_ms) || 15000,
      }),
    });
    if (!res.ok) {
      const err = await res.json().catch(() => ({}));
      serverFormError.value = err.error || "Falha ao atualizar servidor.";
      return;
    }
  } else {
    const slug = (serverForm.value.namespace || serverForm.value.name)
      .toLowerCase()
      .replace(/[^a-z0-9_-]+/g, "-");
    const res = await apiFetch("/api/servers", {
      method: "POST",
      body: JSON.stringify({
        id: slug,
        name: serverForm.value.name.trim(),
        namespace: slug,
        url: serverForm.value.url.trim(),
        transport: serverForm.value.transport,
        auth_header: serverForm.value.auth_header.trim() || null,
        headers: parsedHeaders,
        enabled: true,
        timeout_ms: Number(serverForm.value.timeout_ms) || 15000,
      }),
    });
    if (!res.ok) {
      const err = await res.json().catch(() => ({}));
      serverFormError.value = err.error || "Falha ao adicionar servidor.";
      return;
    }
  }
  showServerModal.value = false;
  await loadAll();
}

async function toggleTool(tool: CachedTool) {
  await apiFetch(`/api/tools/${encodeURIComponent(tool.name)}/toggle`, {
    method: "POST",
    body: JSON.stringify({ enabled: !tool.enabled }),
  });
  await loadAll();
}

function openPlayground(tool: CachedTool) {
  playgroundTool.value = tool;
  playgroundResult.value = null;
  const props = (tool.inputSchema?.properties || {}) as Record<string, { type?: string }>;
  const sample: Record<string, unknown> = {};
  for (const [k, def] of Object.entries(props)) {
    sample[k] = def?.type === "number" || def?.type === "integer" ? 0 : def?.type === "boolean" ? false : "";
  }
  playgroundArgs.value = JSON.stringify(sample, null, 2);
}

async function runPlayground() {
  if (!playgroundTool.value) return;
  playgroundRunning.value = true;
  playgroundResult.value = null;
  try {
    let argsObj: Record<string, unknown> = {};
    try {
      argsObj = JSON.parse(playgroundArgs.value || "{}");
    } catch {
      playgroundResult.value = { ok: false, latency_ms: 0, data: "JSON de argumentos inválido." };
      return;
    }
    const res = await apiFetch("/api/tools/call", {
      method: "POST",
      body: JSON.stringify({ name: playgroundTool.value.name, arguments: argsObj }),
    });
    const payload = await res.json();
    playgroundResult.value = {
      ok: Boolean(payload.ok),
      latency_ms: payload.latency_ms || 0,
      data: JSON.stringify(payload.ok ? payload.result : payload.error, null, 2),
    };
    const logsRes = await apiFetch("/api/logs");
    if (logsRes.ok) callLogs.value = await logsRes.json();
  } finally {
    playgroundRunning.value = false;
  }
}

async function createNamespace() {
  nsError.value = "";
  const res = await apiFetch("/api/namespaces", {
    method: "POST",
    body: JSON.stringify({
      name: nsForm.value.name.trim(),
      description: nsForm.value.description.trim() || null,
    }),
  });
  if (!res.ok) {
    const d = await res.json().catch(() => ({}));
    nsError.value = d.error || "Falha ao criar namespace.";
    return;
  }
  showNsModal.value = false;
  nsForm.value = { name: "", description: "" };
  await loadAll();
}

async function deleteNamespace(id: string) {
  await apiFetch(`/api/namespaces/${encodeURIComponent(id)}`, { method: "DELETE" });
  await loadAll();
}

async function toggleNamespaceServer(nsId: string, serverId: string, active: boolean) {
  await apiFetch(
    `/api/namespaces/${encodeURIComponent(nsId)}/servers/${encodeURIComponent(serverId)}`,
    {
      method: "POST",
      body: JSON.stringify({ active }),
    }
  );
  await loadAll();
}

async function createApiKey() {
  if (!newKeyName.value.trim()) return;
  const res = await apiFetch("/api/keys", {
    method: "POST",
    body: JSON.stringify({ name: newKeyName.value.trim() }),
  });
  const data = await res.json().catch(() => ({}));
  if (res.ok && data.key) {
    createdKeySecret.value = data.key;
    newKeyName.value = "";
    await loadAll();
  }
}

async function deleteApiKey(id: string) {
  await apiFetch(`/api/keys/${encodeURIComponent(id)}`, { method: "DELETE" });
  await loadAll();
}

async function refreshCache() {
  loading.value = true;
  try {
    await apiFetch("/api/refresh", { method: "POST" });
    await loadAll();
  } finally {
    loading.value = false;
  }
}

const toolNamespaces = computed(() => {
  const set = new Set(tools.value.map((t) => t.namespace));
  return Array.from(set).sort();
});

const filteredTools = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  return tools.value.filter((t) => {
    const nsOk = selectedNamespace.value === "all" || t.namespace === selectedNamespace.value;
    const qOk =
      !q ||
      t.name.toLowerCase().includes(q) ||
      (t.description || "").toLowerCase().includes(q);
    return nsOk && qOk;
  });
});

const originUrl = computed(() => window.location.origin);

function formatUptime(sec: number) {
  const s = Math.floor(sec);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m ${s % 60}s`;
}

function formatEpoch(secStr: string) {
  const n = Number(secStr);
  if (!n) return secStr;
  return new Date(n * 1000).toLocaleTimeString();
}

function mcpConfigSnippet(endpointSlug?: string) {
  const url = endpointSlug
    ? `${originUrl.value}/metamcp/${endpointSlug}/mcp`
    : `${originUrl.value}/mcp`;
  return JSON.stringify(
    {
      mcpServers: {
        metamcp: {
          url,
          headers: {
            Authorization: "Bearer <SUA_API_KEY>",
          },
        },
      },
    },
    null,
    2
  );
}

onMounted(loadAll);
</script>

<template>
  <div class="min-h-screen bg-zinc-50 text-zinc-900 transition-colors dark:bg-zinc-950 dark:text-zinc-100">
    <!-- Auth Gate -->
    <div v-if="needsAuth" class="flex min-h-screen items-center justify-center p-4">
      <div class="w-full max-w-md rounded-2xl border border-zinc-200 bg-white p-8 shadow-xl dark:border-zinc-800 dark:bg-zinc-900">
        <div class="mb-6 flex items-center justify-between">
          <div class="flex items-center gap-3.5">
            <div class="flex h-11 w-11 items-center justify-center rounded-xl bg-zinc-900 text-white dark:bg-zinc-100 dark:text-zinc-900">
              <ShieldCheck class="h-5 w-5" />
            </div>
            <div>
              <h1 class="text-lg font-bold tracking-tight">MetaMCP Gateway</h1>
              <p class="text-xs text-zinc-500 dark:text-zinc-400">
                {{ health.toolsTotal }} tools · {{ health.serversHealthy }}/{{ health.serversTotal }} online
              </p>
            </div>
          </div>
          <button
            @click="toggleTheme"
            class="rounded-lg border border-zinc-200 p-2 text-zinc-600 hover:bg-zinc-100 dark:border-zinc-700 dark:text-zinc-300 dark:hover:bg-zinc-800"
            title="Alternar tema"
          >
            <Sun v-if="isDark" class="h-4 w-4" />
            <Moon v-else class="h-4 w-4" />
          </button>
        </div>

        <form v-if="!showTokenLogin" @submit.prevent="submitLogin" class="space-y-4">
          <div>
            <label class="mb-1.5 block text-xs font-medium text-zinc-700 dark:text-zinc-300">E-mail</label>
            <input
              v-model="loginEmail"
              type="email"
              required
              placeholder="seu@email.com"
              class="w-full rounded-lg border border-zinc-300 bg-zinc-50 px-3.5 py-2.5 text-sm focus:border-zinc-900 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:focus:border-zinc-300"
              autofocus
            />
          </div>
          <div>
            <label class="mb-1.5 block text-xs font-medium text-zinc-700 dark:text-zinc-300">Senha</label>
            <input
              v-model="loginPassword"
              type="password"
              required
              placeholder="••••••••"
              class="w-full rounded-lg border border-zinc-300 bg-zinc-50 px-3.5 py-2.5 text-sm focus:border-zinc-900 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:focus:border-zinc-300"
            />
          </div>

          <p v-if="authError" class="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-600 dark:text-rose-300">
            {{ authError }}
          </p>

          <button
            type="submit"
            :disabled="loginLoading"
            class="flex w-full items-center justify-center gap-2 rounded-lg bg-zinc-900 px-4 py-2.5 text-sm font-semibold text-white transition hover:bg-zinc-800 disabled:opacity-50 dark:bg-zinc-100 dark:text-zinc-900 dark:hover:bg-zinc-200"
          >
            {{ loginLoading ? "Entrando..." : "Entrar no Painel" }}
          </button>

          <button
            type="button"
            @click="showTokenLogin = true"
            class="w-full text-center text-xs text-zinc-500 transition hover:text-zinc-800 dark:hover:text-zinc-200"
          >
            Ou acessar com API Key
          </button>
        </form>

        <form v-else @submit.prevent="submitToken" class="space-y-4">
          <div>
            <label class="mb-1.5 block text-xs font-medium text-zinc-700 dark:text-zinc-300">Chave API (`x-mcp-token`)</label>
            <div class="relative">
              <KeyRound class="pointer-events-none absolute left-3 top-2.5 h-4 w-4 text-zinc-400" />
              <input
                v-model="token"
                type="password"
                placeholder="Cole sua API Key..."
                class="w-full rounded-lg border border-zinc-300 bg-zinc-50 py-2.5 pl-9 pr-3 text-sm focus:border-zinc-900 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950 dark:focus:border-zinc-300"
              />
            </div>
          </div>

          <p v-if="authError" class="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-600 dark:text-rose-300">
            {{ authError }}
          </p>

          <button
            type="submit"
            class="flex w-full items-center justify-center gap-2 rounded-lg bg-zinc-900 px-4 py-2.5 text-sm font-semibold text-white transition hover:bg-zinc-800 dark:bg-zinc-100 dark:text-zinc-900 dark:hover:bg-zinc-200"
          >
            Autenticar com Chave
          </button>

          <button
            type="button"
            @click="showTokenLogin = false"
            class="w-full text-center text-xs text-zinc-500 transition hover:text-zinc-800 dark:hover:text-zinc-200"
          >
            Voltar para E-mail e Senha
          </button>
        </form>
      </div>
    </div>

    <!-- Main Dashboard -->
    <div v-else class="flex min-h-screen flex-col lg:flex-row">
      <!-- Sidebar -->
      <aside class="w-full border-b border-zinc-200 bg-white p-5 dark:border-zinc-800 dark:bg-zinc-900/70 lg:w-64 lg:border-b-0 lg:border-r">
        <div class="mb-6 flex items-center justify-between">
          <div class="flex items-center gap-3">
            <div class="flex h-9 w-9 items-center justify-center rounded-lg bg-zinc-900 text-white dark:bg-zinc-100 dark:text-zinc-900">
              <Cpu class="h-4 w-4" />
            </div>
            <div>
              <h1 class="text-sm font-bold tracking-tight">MetaMCP</h1>
              <span class="text-[10px] font-medium text-zinc-500 dark:text-zinc-400">
                v{{ health.version || "1.2.0" }} · Rust
              </span>
            </div>
          </div>
          <button
            @click="toggleTheme"
            class="rounded-lg border border-zinc-200 p-1.5 text-zinc-600 transition hover:bg-zinc-100 dark:border-zinc-700 dark:text-zinc-300 dark:hover:bg-zinc-800"
            title="Alternar tema Claro/Escuro"
          >
            <Sun v-if="isDark" class="h-4 w-4" />
            <Moon v-else class="h-4 w-4" />
          </button>
        </div>

        <nav class="space-y-1">
          <button
            @click="activeTab = 'servers'"
            :class="activeTab === 'servers' ? 'bg-zinc-900 text-white dark:bg-zinc-100 dark:text-zinc-900' : 'text-zinc-600 hover:bg-zinc-100 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100'"
            class="flex w-full items-center justify-between rounded-lg px-3 py-2 text-sm font-medium transition"
          >
            <span class="flex items-center gap-2.5"><Server class="h-4 w-4" /> Servidores</span>
            <span class="rounded bg-black/10 px-1.5 py-0.5 text-xs dark:bg-white/10">{{ servers.length }}</span>
          </button>

          <button
            @click="activeTab = 'tools'"
            :class="activeTab === 'tools' ? 'bg-zinc-900 text-white dark:bg-zinc-100 dark:text-zinc-900' : 'text-zinc-600 hover:bg-zinc-100 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100'"
            class="flex w-full items-center justify-between rounded-lg px-3 py-2 text-sm font-medium transition"
          >
            <span class="flex items-center gap-2.5"><Wrench class="h-4 w-4" /> Ferramentas</span>
            <span class="rounded bg-black/10 px-1.5 py-0.5 text-xs dark:bg-white/10">{{ tools.length }}</span>
          </button>

          <button
            @click="activeTab = 'namespaces'"
            :class="activeTab === 'namespaces' ? 'bg-zinc-900 text-white dark:bg-zinc-100 dark:text-zinc-900' : 'text-zinc-600 hover:bg-zinc-100 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100'"
            class="flex w-full items-center justify-between rounded-lg px-3 py-2 text-sm font-medium transition"
          >
            <span class="flex items-center gap-2.5"><FolderKanban class="h-4 w-4" /> Namespaces</span>
            <span class="rounded bg-black/10 px-1.5 py-0.5 text-xs dark:bg-white/10">{{ namespacesList.length }}</span>
          </button>

          <button
            @click="activeTab = 'keys'"
            :class="activeTab === 'keys' ? 'bg-zinc-900 text-white dark:bg-zinc-100 dark:text-zinc-900' : 'text-zinc-600 hover:bg-zinc-100 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100'"
            class="flex w-full items-center justify-between rounded-lg px-3 py-2 text-sm font-medium transition"
          >
            <span class="flex items-center gap-2.5"><KeyRound class="h-4 w-4" /> API Keys</span>
            <span class="rounded bg-black/10 px-1.5 py-0.5 text-xs dark:bg-white/10">{{ apiKeys.length }}</span>
          </button>

          <button
            @click="activeTab = 'logs'"
            :class="activeTab === 'logs' ? 'bg-zinc-900 text-white dark:bg-zinc-100 dark:text-zinc-900' : 'text-zinc-600 hover:bg-zinc-100 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-100'"
            class="flex w-full items-center justify-between rounded-lg px-3 py-2 text-sm font-medium transition"
          >
            <span class="flex items-center gap-2.5"><ScrollText class="h-4 w-4" /> Logs MCP</span>
            <span class="rounded bg-black/10 px-1.5 py-0.5 text-xs dark:bg-white/10">{{ callLogs.length }}</span>
          </button>
        </nav>

        <div class="mt-8 space-y-2 rounded-xl border border-zinc-200 bg-zinc-50 p-3.5 text-xs dark:border-zinc-800 dark:bg-zinc-950/60">
          <div class="flex items-center justify-between text-zinc-500 dark:text-zinc-400">
            <span>Uptime</span>
            <span class="font-mono text-zinc-800 dark:text-zinc-200">{{ formatUptime(health.uptime) }}</span>
          </div>
          <div class="flex items-center justify-between text-zinc-500 dark:text-zinc-400">
            <span>Online</span>
            <span class="font-semibold text-emerald-600 dark:text-emerald-400">{{ health.serversHealthy }} / {{ health.serversTotal }}</span>
          </div>
          <div class="flex items-center justify-between text-zinc-500 dark:text-zinc-400">
            <span>Tools</span>
            <span class="font-semibold text-zinc-800 dark:text-zinc-200">{{ health.toolsTotal }}</span>
          </div>
        </div>

        <button
          v-if="token"
          @click="logout"
          class="mt-4 flex w-full items-center justify-center gap-2 rounded-lg border border-zinc-200 px-3 py-2 text-xs text-zinc-600 transition hover:bg-zinc-100 dark:border-zinc-800 dark:text-zinc-400 dark:hover:bg-zinc-800 dark:hover:text-zinc-200"
        >
          <LogOut class="h-3.5 w-3.5" /> Sair
        </button>
      </aside>

      <!-- Main Content -->
      <main class="flex-1 p-6 lg:p-8">
        <header class="mb-6 flex flex-wrap items-center justify-between gap-4">
          <div>
            <h2 class="text-2xl font-bold tracking-tight">
              {{
                activeTab === "servers"
                  ? "Servidores MCP"
                  : activeTab === "tools"
                  ? "Ferramentas & Playground"
                  : activeTab === "namespaces"
                  ? "Namespaces & Endpoints"
                  : activeTab === "keys"
                  ? "Chaves de API"
                  : "Logs de Chamadas MCP"
              }}
            </h2>
            <p class="text-sm text-zinc-500 dark:text-zinc-400">
              Gateway MCP unificado em Rust com suporte a Headers customizados, OAuth e Streamable HTTP.
            </p>
          </div>
          <div class="flex items-center gap-2.5">
            <button
              v-if="activeTab === 'servers'"
              @click="showInstallModal = true; installResult = null"
              class="inline-flex items-center gap-2 rounded-lg border border-zinc-300 bg-white px-3.5 py-2 text-sm font-medium text-zinc-800 transition hover:bg-zinc-100 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-200 dark:hover:bg-zinc-800"
            >
              <Download class="h-4 w-4" /> Instalar MCP
            </button>
            <button
              v-if="activeTab === 'servers'"
              @click="openAddModal"
              class="inline-flex items-center gap-2 rounded-lg border border-zinc-300 bg-white px-3.5 py-2 text-sm font-medium text-zinc-800 transition hover:bg-zinc-100 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-200 dark:hover:bg-zinc-800"
            >
              <Plus class="h-4 w-4" /> Novo Servidor
            </button>
            <button
              v-if="activeTab === 'namespaces'"
              @click="showNsModal = true"
              class="inline-flex items-center gap-2 rounded-lg border border-zinc-300 bg-white px-3.5 py-2 text-sm font-medium text-zinc-800 transition hover:bg-zinc-100 dark:border-zinc-700 dark:bg-zinc-900 dark:text-zinc-200 dark:hover:bg-zinc-800"
            >
              <Plus class="h-4 w-4" /> Novo Namespace
            </button>
            <button
              @click="refreshCache"
              :disabled="loading"
              class="inline-flex items-center gap-2 rounded-lg bg-zinc-900 px-3.5 py-2 text-sm font-semibold text-white transition hover:bg-zinc-800 disabled:opacity-50 dark:bg-zinc-100 dark:text-zinc-900 dark:hover:bg-zinc-200"
            >
              <RefreshCw :class="{ 'animate-spin': loading }" class="h-4 w-4" /> Sincronizar
            </button>
          </div>
        </header>

        <!-- TAB 1: SERVERS -->
        <section v-if="activeTab === 'servers'" class="space-y-4">
          <div class="grid gap-4 sm:grid-cols-3">
            <div class="rounded-xl border border-zinc-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900/60">
              <div class="flex items-center justify-between text-xs text-zinc-500 dark:text-zinc-400">
                <span>Servidores Ativos</span>
                <Activity class="h-4 w-4 text-emerald-500" />
              </div>
              <p class="mt-2 text-2xl font-bold">{{ health.serversHealthy }} <span class="text-sm font-normal text-zinc-400">/ {{ health.serversTotal }}</span></p>
            </div>
            <div class="rounded-xl border border-zinc-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900/60">
              <div class="flex items-center justify-between text-xs text-zinc-500 dark:text-zinc-400">
                <span>Ferramentas Agregadas</span>
                <Wrench class="h-4 w-4 text-zinc-500" />
              </div>
              <p class="mt-2 text-2xl font-bold">{{ health.toolsTotal }}</p>
            </div>
            <div class="rounded-xl border border-zinc-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900/60">
              <div class="flex items-center justify-between text-xs text-zinc-500 dark:text-zinc-400">
                <span>Endpoint Unificado</span>
                <Cpu class="h-4 w-4 text-zinc-500" />
              </div>
              <p class="mt-2 truncate font-mono text-sm font-medium">{{ originUrl }}/mcp</p>
            </div>
          </div>

          <div class="space-y-3">
            <div
              v-for="srv in servers"
              :key="srv.id"
              class="rounded-xl border border-zinc-200 bg-white p-4 transition hover:border-zinc-300 dark:border-zinc-800 dark:bg-zinc-900/60 dark:hover:border-zinc-700"
            >
              <div class="flex flex-wrap items-center justify-between gap-4">
                <div class="min-w-0 flex-1 space-y-1">
                  <div class="flex flex-wrap items-center gap-2">
                    <span class="font-semibold">{{ srv.name }}</span>
                    <span class="rounded bg-zinc-100 px-2 py-0.5 font-mono text-xs text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300">
                      {{ srv.namespace }}
                    </span>
                    <span class="rounded border border-zinc-200 px-2 py-0.5 text-[11px] uppercase text-zinc-500 dark:border-zinc-700 dark:text-zinc-400">
                      {{ srv.transport }}
                    </span>
                    <span v-if="srv.has_bearer" class="rounded bg-zinc-100 px-2 py-0.5 text-[11px] text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300">
                      Bearer
                    </span>
                    <span v-if="srv.has_oauth" class="rounded bg-zinc-100 px-2 py-0.5 text-[11px] text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300">
                      OAuth
                    </span>
                    <span
                      v-for="hk in srv.header_keys || []"
                      :key="hk"
                      class="rounded bg-zinc-100 px-2 py-0.5 font-mono text-[11px] text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300"
                    >
                      {{ hk }}
                    </span>
                    <span
                      v-if="srv.healthy"
                      class="inline-flex items-center gap-1 rounded-full bg-emerald-500/10 px-2.5 py-0.5 text-xs font-medium text-emerald-700 dark:text-emerald-300"
                    >
                      <CheckCircle2 class="h-3 w-3" /> Online · {{ srv.tools_count }} tools
                    </span>
                    <span
                      v-else
                      class="inline-flex items-center gap-1 rounded-full bg-amber-500/10 px-2.5 py-0.5 text-xs font-medium text-amber-700 dark:text-amber-300"
                    >
                      <XCircle class="h-3 w-3" /> {{ srv.last_error || "Offline" }}
                    </span>
                  </div>
                  <p class="truncate font-mono text-xs text-zinc-500 dark:text-zinc-400">{{ srv.url }}</p>
                </div>

                <div class="flex items-center gap-2">
                  <button
                    @click="testServer(srv)"
                    :disabled="testingServerId === srv.id"
                    class="inline-flex items-center gap-1.5 rounded-lg border border-zinc-200 px-2.5 py-1.5 text-xs font-medium text-zinc-700 transition hover:bg-zinc-100 disabled:opacity-50 dark:border-zinc-700 dark:text-zinc-300 dark:hover:bg-zinc-800"
                    title="Testar conexão"
                  >
                    <FlaskConical class="h-3.5 w-3.5" />
                    {{ testingServerId === srv.id ? "Testando..." : "Testar" }}
                  </button>
                  <button
                    @click="openEditModal(srv)"
                    class="inline-flex items-center gap-1.5 rounded-lg border border-zinc-200 px-2.5 py-1.5 text-xs font-medium text-zinc-700 transition hover:bg-zinc-100 dark:border-zinc-700 dark:text-zinc-300 dark:hover:bg-zinc-800"
                    title="Editar servidor"
                  >
                    <Pencil class="h-3.5 w-3.5" /> Editar
                  </button>
                  <button
                    @click="toggleServer(srv)"
                    :class="srv.enabled ? 'bg-emerald-500/10 text-emerald-700 border-emerald-500/30 dark:text-emerald-300' : 'bg-zinc-100 text-zinc-500 border-zinc-200 dark:bg-zinc-800 dark:text-zinc-400 dark:border-zinc-700'"
                    class="rounded-lg border px-3 py-1.5 text-xs font-semibold transition"
                  >
                    {{ srv.enabled ? "Ativo" : "Inativo" }}
                  </button>
                  <button
                    @click="deleteServer(srv)"
                    class="rounded-lg border border-zinc-200 p-1.5 text-zinc-500 transition hover:border-rose-500/40 hover:text-rose-500 dark:border-zinc-700 dark:text-zinc-400"
                    title="Remover servidor"
                  >
                    <Trash2 class="h-4 w-4" />
                  </button>
                </div>
              </div>

              <!-- Resultado do teste sob demanda -->
              <div
                v-if="testResults[srv.id]"
                :class="testResults[srv.id].ok ? 'border-emerald-500/30 bg-emerald-500/5 text-emerald-700 dark:text-emerald-300' : 'border-rose-500/30 bg-rose-500/5 text-rose-700 dark:text-rose-300'"
                class="mt-3 flex flex-wrap items-center justify-between gap-2 rounded-lg border px-3 py-2 text-xs"
              >
                <span v-if="testResults[srv.id].ok">
                  Conexão OK em <strong>{{ testResults[srv.id].latency_ms }} ms</strong> · {{ testResults[srv.id].tools_count }} ferramentas descobertas.
                </span>
                <span v-else>
                  Falha em <strong>{{ testResults[srv.id].latency_ms }} ms</strong>: {{ testResults[srv.id].error }}
                </span>
                <button @click="delete testResults[srv.id]" class="opacity-70 hover:opacity-100">
                  <X class="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          </div>
        </section>

        <!-- TAB 2: TOOLS & PLAYGROUND -->
        <section v-if="activeTab === 'tools'" class="space-y-4">
          <div class="flex flex-wrap gap-3">
            <div class="relative flex-1 min-w-[220px]">
              <Search class="pointer-events-none absolute left-3 top-2.5 h-4 w-4 text-zinc-400" />
              <input
                v-model="searchQuery"
                type="text"
                placeholder="Buscar ferramenta por nome ou descrição..."
                class="w-full rounded-lg border border-zinc-300 bg-white py-2 pl-9 pr-3 text-sm focus:border-zinc-900 focus:outline-none dark:border-zinc-700 dark:bg-zinc-900 dark:focus:border-zinc-300"
              />
            </div>
            <select
              v-model="selectedNamespace"
              class="rounded-lg border border-zinc-300 bg-white px-3 py-2 text-sm focus:border-zinc-900 focus:outline-none dark:border-zinc-700 dark:bg-zinc-900"
            >
              <option value="all">Todos os namespaces</option>
              <option v-for="ns in toolNamespaces" :key="ns" :value="ns">{{ ns }}</option>
            </select>
          </div>

          <div class="grid gap-3 md:grid-cols-2">
            <div
              v-for="tool in filteredTools"
              :key="tool.name"
              :class="{ 'opacity-55': !tool.enabled }"
              class="flex flex-col justify-between rounded-xl border border-zinc-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900/60"
            >
              <div>
                <div class="flex items-start justify-between gap-2">
                  <code class="break-all text-sm font-semibold">{{ tool.name }}</code>
                  <span class="shrink-0 rounded bg-zinc-100 px-2 py-0.5 text-[11px] text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300">
                    {{ tool.namespace }}
                  </span>
                </div>
                <p class="mt-2 line-clamp-2 text-xs text-zinc-500 dark:text-zinc-400">
                  {{ tool.description || "Sem descrição informada pelo upstream." }}
                </p>
              </div>
              <div class="mt-3 flex items-center justify-end gap-2 border-t border-zinc-100 pt-3 dark:border-zinc-800">
                <button
                  @click="toggleTool(tool)"
                  :class="tool.enabled ? 'text-emerald-700 bg-emerald-500/10 dark:text-emerald-300' : 'text-zinc-500 bg-zinc-100 dark:bg-zinc-800 dark:text-zinc-400'"
                  class="rounded-md px-2.5 py-1 text-xs font-medium"
                >
                  {{ tool.enabled ? "Ativa" : "Desativada" }}
                </button>
                <button
                  @click="openPlayground(tool)"
                  class="inline-flex items-center gap-1 rounded-md border border-zinc-200 px-2.5 py-1 text-xs font-medium hover:bg-zinc-100 dark:border-zinc-700 dark:hover:bg-zinc-800"
                >
                  <Play class="h-3 w-3" /> Testar Tool
                </button>
              </div>
            </div>
          </div>
        </section>

        <!-- TAB 3: NAMESPACES & ENDPOINTS -->
        <section v-if="activeTab === 'namespaces'" class="space-y-4">
          <div class="rounded-xl border border-zinc-200 bg-white p-5 dark:border-zinc-800 dark:bg-zinc-900/60">
            <div class="flex flex-wrap items-center justify-between gap-3">
              <div>
                <h3 class="text-sm font-semibold">Instalar no Cliente MCP (1-Clique)</h3>
                <p class="text-xs text-zinc-500 dark:text-zinc-400">Escolha o aplicativo e o endpoint para gerar a configuração pronta.</p>
              </div>
              <div class="flex flex-wrap items-center gap-2">
                <select v-model="installClient" class="rounded-lg border border-zinc-300 bg-zinc-50 px-2.5 py-1.5 text-xs dark:border-zinc-700 dark:bg-zinc-950">
                  <option value="antigravity">Antigravity</option>
                  <option value="claude-cli">Claude Code (CLI)</option>
                  <option value="cursor">Cursor</option>
                  <option value="vscode">VS Code</option>
                  <option value="windsurf">Windsurf</option>
                  <option value="opencode">OpenCode</option>
                </select>
                <select v-model="installEndpointSlug" class="rounded-lg border border-zinc-300 bg-zinc-50 px-2.5 py-1.5 text-xs dark:border-zinc-700 dark:bg-zinc-950">
                  <option value="">Global (/mcp)</option>
                  <option v-for="ns in namespacesList" :key="ns.id" :value="ns.name">/metamcp/{{ ns.name }}/mcp</option>
                </select>
                <a
                  v-if="installClient === 'vscode'"
                  :href="vscodeInstallDeepLink(installEndpointSlug)"
                  class="inline-flex items-center gap-1.5 rounded-lg bg-zinc-900 px-3 py-1.5 text-xs font-semibold text-white dark:bg-zinc-100 dark:text-zinc-900"
                >
                  <Download class="h-3.5 w-3.5" /> Instalar no VS Code
                </a>
                <button
                  @click="copyText(clientInstallSnippet(installClient, installEndpointSlug))"
                  class="inline-flex items-center gap-1.5 rounded-lg border border-zinc-200 px-3 py-1.5 text-xs font-medium hover:bg-zinc-100 dark:border-zinc-700 dark:hover:bg-zinc-800"
                >
                  <Check v-if="copiedText === clientInstallSnippet(installClient, installEndpointSlug)" class="h-3.5 w-3.5 text-emerald-500" />
                  <Copy v-else class="h-3.5 w-3.5" />
                  Copiar Configuração
                </button>
              </div>
            </div>
            <pre class="mt-3 overflow-x-auto rounded-lg border border-zinc-200 bg-zinc-50 p-3 text-xs dark:border-zinc-800 dark:bg-zinc-950">{{ clientInstallSnippet(installClient, installEndpointSlug) }}</pre>
          </div>

          <div v-for="ns in namespacesList" :key="ns.id" class="rounded-xl border border-zinc-200 bg-white p-5 dark:border-zinc-800 dark:bg-zinc-900/60">
            <div class="flex flex-wrap items-center justify-between gap-3">
              <div>
                <div class="flex items-center gap-2">
                  <h3 class="font-semibold">{{ ns.name }}</h3>
                  <code class="rounded bg-zinc-100 px-2 py-0.5 text-xs text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300">
                    /metamcp/{{ ns.name }}/mcp
                  </code>
                </div>
                <p v-if="ns.description" class="mt-1 text-xs text-zinc-500 dark:text-zinc-400">{{ ns.description }}</p>
              </div>
              <div class="flex items-center gap-2">
                <button
                  @click="copyText(mcpConfigSnippet(ns.name))"
                  class="inline-flex items-center gap-1.5 rounded-lg border border-zinc-200 px-2.5 py-1.5 text-xs font-medium hover:bg-zinc-100 dark:border-zinc-700 dark:hover:bg-zinc-800"
                >
                  <Copy class="h-3.5 w-3.5" /> Copiar JSON
                </button>
                <button
                  @click="deleteNamespace(ns.id)"
                  class="rounded-lg border border-zinc-200 p-1.5 text-zinc-500 hover:border-rose-500/40 hover:text-rose-500 dark:border-zinc-700"
                >
                  <Trash2 class="h-4 w-4" />
                </button>
              </div>
            </div>

            <div class="mt-4 flex flex-wrap gap-2">
              <button
                v-for="srv in servers"
                :key="srv.id"
                @click="
                  toggleNamespaceServer(
                    ns.id,
                    srv.id,
                    !ns.servers.some((s) => s.server_id === srv.id && s.status === 'ACTIVE')
                  )
                "
                :class="
                  ns.servers.some((s) => s.server_id === srv.id && s.status === 'ACTIVE')
                    ? 'border-emerald-500/40 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300'
                    : 'border-zinc-200 bg-zinc-50 text-zinc-500 dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-400'
                "
                class="rounded-lg border px-2.5 py-1 text-xs font-medium transition"
              >
                {{ srv.name }}
              </button>
            </div>
          </div>
        </section>

        <!-- TAB 4: API KEYS -->
        <section v-if="activeTab === 'keys'" class="space-y-4">
          <form @submit.prevent="createApiKey" class="flex flex-wrap gap-2.5 rounded-xl border border-zinc-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900/60">
            <input
              v-model="newKeyName"
              type="text"
              placeholder="Nome da chave (ex: Antigravity, Cursor, CI/CD)"
              class="flex-1 min-w-[220px] rounded-lg border border-zinc-300 bg-zinc-50 px-3 py-2 text-sm focus:border-zinc-900 focus:outline-none dark:border-zinc-700 dark:bg-zinc-950"
            />
            <button
              type="submit"
              class="inline-flex items-center gap-2 rounded-lg bg-zinc-900 px-4 py-2 text-sm font-semibold text-white hover:bg-zinc-800 dark:bg-zinc-100 dark:text-zinc-900 dark:hover:bg-zinc-200"
            >
              <Plus class="h-4 w-4" /> Gerar API Key
            </button>
          </form>

          <div v-if="createdKeySecret" class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-emerald-500/40 bg-emerald-500/10 p-4 text-xs text-emerald-800 dark:text-emerald-200">
            <div>
              <p class="font-semibold">Chave criada com sucesso (copie agora, não será exibida novamente):</p>
              <code class="mt-1 block font-mono text-sm">{{ createdKeySecret }}</code>
            </div>
            <button
              @click="copyText(createdKeySecret)"
              class="inline-flex items-center gap-1.5 rounded-lg border border-emerald-500/40 px-3 py-1.5 font-medium"
            >
              <Copy class="h-3.5 w-3.5" /> Copiar
            </button>
          </div>

          <div class="space-y-2.5">
            <div
              v-for="k in apiKeys"
              :key="k.id"
              class="flex items-center justify-between rounded-xl border border-zinc-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900/60"
            >
              <div>
                <p class="font-medium">{{ k.name }}</p>
                <p class="font-mono text-xs text-zinc-500 dark:text-zinc-400">{{ k.key_prefix }}</p>
              </div>
              <button
                @click="deleteApiKey(k.id)"
                class="rounded-lg border border-zinc-200 p-1.5 text-zinc-500 hover:border-rose-500/40 hover:text-rose-500 dark:border-zinc-700"
                title="Revogar API Key"
              >
                <Trash2 class="h-4 w-4" />
              </button>
            </div>
          </div>
        </section>

        <!-- TAB 5: CALL LOGS -->
        <section v-if="activeTab === 'logs'" class="rounded-xl border border-zinc-200 bg-white dark:border-zinc-800 dark:bg-zinc-900/60 overflow-hidden">
          <div v-if="!callLogs.length" class="p-8 text-center text-sm text-zinc-500 dark:text-zinc-400">
            Nenhuma chamada `tools/call` registrada nesta sessão ainda.
          </div>
          <div v-else class="overflow-x-auto">
            <table class="w-full text-left text-xs">
              <thead class="border-b border-zinc-200 bg-zinc-50 text-zinc-500 dark:border-zinc-800 dark:bg-zinc-950/60 dark:text-zinc-400">
                <tr>
                  <th class="px-4 py-3 font-medium">Hora</th>
                  <th class="px-4 py-3 font-medium">Servidor</th>
                  <th class="px-4 py-3 font-medium">Ferramenta</th>
                  <th class="px-4 py-3 font-medium">Latência</th>
                  <th class="px-4 py-3 font-medium">Status</th>
                </tr>
              </thead>
              <tbody class="divide-y divide-zinc-100 dark:divide-zinc-800">
                <tr v-for="log in callLogs" :key="log.id">
                  <td class="px-4 py-3 font-mono text-zinc-500">{{ formatEpoch(log.timestamp) }}</td>
                  <td class="px-4 py-3 font-medium">{{ log.server_name }}</td>
                  <td class="px-4 py-3 font-mono">{{ log.tool_name }}</td>
                  <td class="px-4 py-3 font-mono">{{ log.latency_ms }} ms</td>
                  <td class="px-4 py-3">
                    <span v-if="log.ok" class="rounded-full bg-emerald-500/10 px-2 py-0.5 text-emerald-700 dark:text-emerald-300">OK</span>
                    <span v-else class="rounded-full bg-rose-500/10 px-2 py-0.5 text-rose-700 dark:text-rose-300" :title="log.error">Erro</span>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
        </section>
      </main>
    </div>

    <!-- Modal Add / Edit Server -->
    <div v-if="showServerModal" class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-xs">
      <div class="w-full max-w-lg rounded-2xl border border-zinc-200 bg-white p-6 shadow-2xl dark:border-zinc-800 dark:bg-zinc-900">
        <div class="mb-4 flex items-center justify-between">
          <h3 class="text-lg font-bold">{{ editingServerId ? "Editar Servidor MCP" : "Novo Servidor MCP" }}</h3>
          <button @click="showServerModal = false" class="rounded-lg p-1 text-zinc-400 hover:bg-zinc-100 dark:hover:bg-zinc-800">
            <X class="h-4 w-4" />
          </button>
        </div>

        <div class="space-y-3">
          <div class="grid gap-3 sm:grid-cols-2">
            <div>
              <label class="mb-1 block text-xs font-medium text-zinc-600 dark:text-zinc-400">Nome</label>
              <input v-model="serverForm.name" placeholder="ex: github" class="w-full rounded-lg border border-zinc-300 bg-zinc-50 px-3 py-2 text-sm dark:border-zinc-700 dark:bg-zinc-950" />
            </div>
            <div>
              <label class="mb-1 block text-xs font-medium text-zinc-600 dark:text-zinc-400">Transporte</label>
              <select v-model="serverForm.transport" class="w-full rounded-lg border border-zinc-300 bg-zinc-50 px-3 py-2 text-sm dark:border-zinc-700 dark:bg-zinc-950">
                <option value="streamable_http">STREAMABLE_HTTP</option>
                <option value="sse">SSE</option>
              </select>
            </div>
          </div>

          <div>
            <label class="mb-1 block text-xs font-medium text-zinc-600 dark:text-zinc-400">URL Streamable HTTP</label>
            <input v-model="serverForm.url" placeholder="https://.../mcp" class="w-full rounded-lg border border-zinc-300 bg-zinc-50 px-3 py-2 text-sm font-mono dark:border-zinc-700 dark:bg-zinc-950" />
          </div>

          <div>
            <label class="mb-1 block text-xs font-medium text-zinc-600 dark:text-zinc-400">
              Bearer Token {{ editingServerId ? "(deixe vazio para manter atual)" : "(opcional)" }}
            </label>
            <input v-model="serverForm.auth_header" type="password" placeholder="Bearer ..." class="w-full rounded-lg border border-zinc-300 bg-zinc-50 px-3 py-2 text-sm dark:border-zinc-700 dark:bg-zinc-950" />
          </div>

          <div>
            <label class="mb-1 block text-xs font-medium text-zinc-600 dark:text-zinc-400">
              Headers Customizados (JSON ou `Chave: Valor` por linha) {{ editingServerId ? "(vazio mantém atuais)" : "" }}
            </label>
            <textarea
              v-model="serverForm.headersText"
              rows="3"
              placeholder='{"Authorization": "Bearer ..."}'
              class="w-full rounded-lg border border-zinc-300 bg-zinc-50 px-3 py-2 font-mono text-xs dark:border-zinc-700 dark:bg-zinc-950"
            />
          </div>

          <div v-if="editingServerId" class="flex flex-wrap gap-4 text-xs text-zinc-500">
            <label class="inline-flex items-center gap-1.5">
              <input type="checkbox" v-model="serverForm.clear_auth" /> Limpar Bearer Token
            </label>
            <label class="inline-flex items-center gap-1.5">
              <input type="checkbox" v-model="serverForm.clear_headers" /> Limpar Headers
            </label>
          </div>

          <p v-if="serverFormError" class="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-600 dark:text-rose-300">
            {{ serverFormError }}
          </p>
        </div>

        <div class="mt-5 flex justify-end gap-2">
          <button @click="showServerModal = false" class="rounded-lg border border-zinc-300 px-4 py-2 text-sm dark:border-zinc-700">Cancelar</button>
          <button @click="saveServer" class="rounded-lg bg-zinc-900 px-4 py-2 text-sm font-semibold text-white dark:bg-zinc-100 dark:text-zinc-900">
            {{ editingServerId ? "Salvar Alterações" : "Adicionar" }}
          </button>
        </div>
      </div>
    </div>

    <!-- Modal Tool Playground -->
    <div v-if="playgroundTool" class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-xs">
      <div class="w-full max-w-2xl rounded-2xl border border-zinc-200 bg-white p-6 shadow-2xl dark:border-zinc-800 dark:bg-zinc-900">
        <div class="mb-4 flex items-center justify-between">
          <div>
            <h3 class="font-mono text-base font-bold">{{ playgroundTool.name }}</h3>
            <p class="text-xs text-zinc-500 dark:text-zinc-400">{{ playgroundTool.description }}</p>
          </div>
          <button @click="playgroundTool = null" class="rounded-lg p-1 text-zinc-400 hover:bg-zinc-100 dark:hover:bg-zinc-800">
            <X class="h-4 w-4" />
          </button>
        </div>

        <label class="mb-1 block text-xs font-medium text-zinc-600 dark:text-zinc-400">Argumentos (JSON)</label>
        <textarea
          v-model="playgroundArgs"
          rows="6"
          class="w-full rounded-lg border border-zinc-300 bg-zinc-50 p-3 font-mono text-xs dark:border-zinc-700 dark:bg-zinc-950"
        />

        <div class="mt-3 flex justify-end">
          <button
            @click="runPlayground"
            :disabled="playgroundRunning"
            class="inline-flex items-center gap-2 rounded-lg bg-zinc-900 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50 dark:bg-zinc-100 dark:text-zinc-900"
          >
            <Play class="h-4 w-4" /> {{ playgroundRunning ? "Executando..." : "Executar Ferramenta" }}
          </button>
        </div>

        <div v-if="playgroundResult" class="mt-4">
          <div class="mb-1 flex items-center justify-between text-xs">
            <span :class="playgroundResult.ok ? 'text-emerald-600 dark:text-emerald-400' : 'text-rose-600 dark:text-rose-400'" class="font-semibold">
              {{ playgroundResult.ok ? "Sucesso" : "Erro" }} · {{ playgroundResult.latency_ms }} ms
            </span>
          </div>
          <pre class="max-h-64 overflow-auto rounded-lg border border-zinc-200 bg-zinc-50 p-3 font-mono text-xs dark:border-zinc-800 dark:bg-zinc-950">{{ playgroundResult.data }}</pre>
        </div>
      </div>
    </div>

    <!-- Modal Install MCP (JSON Import + Presets) -->
    <div v-if="showInstallModal" class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-xs">
      <div class="w-full max-w-2xl rounded-2xl border border-zinc-200 bg-white p-6 shadow-2xl dark:border-zinc-800 dark:bg-zinc-900">
        <div class="mb-4 flex items-center justify-between">
          <div>
            <h3 class="text-lg font-bold">Instalar Servidor MCP</h3>
            <p class="text-xs text-zinc-500 dark:text-zinc-400">Escolha um preset rápido ou cole um bloco JSON padrão `mcpServers`.</p>
          </div>
          <button @click="showInstallModal = false" class="rounded-lg p-1 text-zinc-400 hover:bg-zinc-100 dark:hover:bg-zinc-800">
            <X class="h-4 w-4" />
          </button>
        </div>

        <div class="mb-3 flex flex-wrap gap-2">
          <button
            v-for="p in installPresets"
            :key="p.label"
            @click="applyInstallPreset(p.json)"
            class="rounded-lg border border-zinc-200 bg-zinc-50 px-2.5 py-1 text-xs font-medium hover:bg-zinc-100 dark:border-zinc-700 dark:bg-zinc-950 dark:hover:bg-zinc-800"
          >
            + {{ p.label }}
          </button>
        </div>

        <textarea
          v-model="installJson"
          rows="9"
          class="w-full rounded-lg border border-zinc-300 bg-zinc-50 p-3 font-mono text-xs dark:border-zinc-700 dark:bg-zinc-950"
        />

        <div v-if="installResult" class="mt-3 space-y-1.5 rounded-lg border border-zinc-200 bg-zinc-50 p-3 text-xs dark:border-zinc-800 dark:bg-zinc-950">
          <p v-if="installResult.error" class="text-rose-600 dark:text-rose-400">{{ installResult.error }}</p>
          <p v-if="installResult.installed.length" class="text-emerald-600 dark:text-emerald-400">
            Instalados: {{ installResult.installed.join(", ") }}
          </p>
          <ul v-if="installResult.skipped.length" class="list-disc pl-4 text-amber-600 dark:text-amber-400">
            <li v-for="s in installResult.skipped" :key="s.name">{{ s.name }}: {{ s.reason }}</li>
          </ul>
        </div>

        <div class="mt-5 flex justify-end gap-2">
          <button @click="showInstallModal = false" class="rounded-lg border border-zinc-300 px-4 py-2 text-sm dark:border-zinc-700">Fechar</button>
          <button
            @click="submitInstallJson"
            :disabled="installBusy"
            class="inline-flex items-center gap-2 rounded-lg bg-zinc-900 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50 dark:bg-zinc-100 dark:text-zinc-900"
          >
            <Download class="h-4 w-4" /> {{ installBusy ? "Instalando..." : "Instalar no MetaMCP" }}
          </button>
        </div>
      </div>
    </div>

    <!-- Modal Create Namespace -->
    <div v-if="showNsModal" class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-xs">
      <div class="w-full max-w-md rounded-2xl border border-zinc-200 bg-white p-6 shadow-2xl dark:border-zinc-800 dark:bg-zinc-900">
        <h3 class="mb-4 text-lg font-bold">Novo Namespace</h3>
        <div class="space-y-3">
          <input v-model="nsForm.name" placeholder="Nome (ex: producao-backend)" class="w-full rounded-lg border border-zinc-300 bg-zinc-50 px-3 py-2 text-sm dark:border-zinc-700 dark:bg-zinc-950" />
          <input v-model="nsForm.description" placeholder="Descrição (opcional)" class="w-full rounded-lg border border-zinc-300 bg-zinc-50 px-3 py-2 text-sm dark:border-zinc-700 dark:bg-zinc-950" />
          <p v-if="nsError" class="text-xs text-rose-500">{{ nsError }}</p>
        </div>
        <div class="mt-5 flex justify-end gap-2">
          <button @click="showNsModal = false" class="rounded-lg border border-zinc-300 px-4 py-2 text-sm dark:border-zinc-700">Cancelar</button>
          <button @click="createNamespace" class="rounded-lg bg-zinc-900 px-4 py-2 text-sm font-semibold text-white dark:bg-zinc-100 dark:text-zinc-900">Criar</button>
        </div>
      </div>
    </div>
  </div>
</template>
