<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import {
  Activity,
  CheckCircle2,
  Cpu,
  KeyRound,
  Layers,
  LogOut,
  Plus,
  RefreshCw,
  Search,
  Server,
  ShieldCheck,
  Terminal,
  Trash2,
  Wrench,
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
}

interface CachedTool {
  server_id: string;
  namespace: string;
  original_name: string;
  name: string;
  description?: string;
  inputSchema: Record<string, unknown>;
}

const activeTab = ref<"servers" | "tools" | "endpoints">("servers");
const servers = ref<ServerStatus[]>([]);
const tools = ref<CachedTool[]>([]);
const health = ref({ serversTotal: 0, serversHealthy: 0, toolsTotal: 0, uptime: 0 });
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
const showAddModal = ref(false);

const newServer = ref({
  id: "",
  name: "",
  namespace: "",
  url: "",
  auth_header: "",
});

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

    const [srvRes, toolsRes] = await Promise.all([
      apiFetch("/api/servers"),
      apiFetch("/api/tools"),
    ]);

    if (srvRes.status === 401 || toolsRes.status === 401) {
      needsAuth.value = true;
      if (token.value) {
        authError.value = "Chave API inválida ou expirada.";
      }
      return;
    }

    needsAuth.value = false;
    if (srvRes.ok) servers.value = await srvRes.json();
    if (toolsRes.ok) tools.value = await toolsRes.json();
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

async function addServer() {
  if (!newServer.value.name || !newServer.value.url) return;
  const slug = (newServer.value.namespace || newServer.value.name)
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-");
  await apiFetch("/api/servers", {
    method: "POST",
    body: JSON.stringify({
      id: slug,
      name: newServer.value.name.trim(),
      namespace: slug,
      url: newServer.value.url.trim(),
      transport: "streamable_http",
      auth_header: newServer.value.auth_header.trim() || null,
      enabled: true,
      timeout_ms: 15000,
    }),
  });
  showAddModal.value = false;
  newServer.value = { id: "", name: "", namespace: "", url: "", auth_header: "" };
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

const namespaces = computed(() => {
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

onMounted(loadAll);
</script>

<template>
  <div class="min-h-screen bg-slate-950 text-slate-100">
    <!-- Auth Gate -->
    <div v-if="needsAuth" class="flex min-h-screen items-center justify-center bg-[radial-gradient(ellipse_at_top,_var(--tw-gradient-stops))] from-emerald-950/30 via-slate-950 to-slate-950 p-4">
      <div class="w-full max-w-md rounded-2xl border border-slate-800/90 bg-slate-900/90 p-8 shadow-2xl backdrop-blur">
        <div class="mb-6 flex items-center gap-3.5">
          <div class="flex h-12 w-12 items-center justify-center rounded-xl bg-emerald-500/15 text-emerald-400 ring-1 ring-emerald-500/30">
            <ShieldCheck class="h-6 w-6" />
          </div>
          <div>
            <h1 class="text-xl font-bold tracking-tight text-white">MetaMCP Gateway</h1>
            <p class="text-xs text-slate-400">{{ health.toolsTotal }} ferramentas · {{ health.serversHealthy }}/{{ health.serversTotal }} servidores online</p>
          </div>
        </div>

        <form v-if="!showTokenLogin" @submit.prevent="submitLogin" class="space-y-4">
          <div>
            <label class="mb-1.5 block text-xs font-medium text-slate-300">E-mail</label>
            <input
              v-model="loginEmail"
              type="email"
              required
              placeholder="seu@email.com"
              class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3.5 py-2.5 text-sm text-white placeholder-slate-500 focus:border-emerald-500 focus:outline-none"
              autofocus
            />
          </div>
          <div>
            <label class="mb-1.5 block text-xs font-medium text-slate-300">Senha</label>
            <input
              v-model="loginPassword"
              type="password"
              required
              placeholder="••••••••"
              class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3.5 py-2.5 text-sm text-white placeholder-slate-500 focus:border-emerald-500 focus:outline-none"
            />
          </div>

          <p v-if="authError" class="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
            {{ authError }}
          </p>

          <button
            type="submit"
            :disabled="loginLoading"
            class="flex w-full items-center justify-center gap-2 rounded-lg bg-emerald-600 px-4 py-2.5 text-sm font-semibold text-white transition hover:bg-emerald-500 disabled:opacity-50"
          >
            {{ loginLoading ? "Entrando..." : "Entrar no Painel" }}
          </button>

          <button
            type="button"
            @click="showTokenLogin = true"
            class="w-full text-center text-xs text-slate-500 transition hover:text-slate-300"
          >
            Ou acessar com API Key
          </button>
        </form>

        <form v-else @submit.prevent="submitToken" class="space-y-4">
          <div>
            <label class="mb-1.5 block text-xs font-medium text-slate-300">Chave API (`x-mcp-token`)</label>
            <div class="relative">
              <KeyRound class="pointer-events-none absolute left-3 top-2.5 h-4 w-4 text-slate-500" />
              <input
                v-model="token"
                type="password"
                placeholder="Cole sua API Key..."
                class="w-full rounded-lg border border-slate-700 bg-slate-950 py-2.5 pl-9 pr-3 text-sm text-white placeholder-slate-500 focus:border-emerald-500 focus:outline-none"
              />
            </div>
          </div>

          <p v-if="authError" class="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
            {{ authError }}
          </p>

          <button
            type="submit"
            class="flex w-full items-center justify-center gap-2 rounded-lg bg-emerald-600 px-4 py-2.5 text-sm font-semibold text-white transition hover:bg-emerald-500"
          >
            Autenticar com Chave
          </button>

          <button
            type="button"
            @click="showTokenLogin = false"
            class="w-full text-center text-xs text-slate-500 transition hover:text-slate-300"
          >
            Voltar para E-mail e Senha
          </button>
        </form>
      </div>
    </div>

    <!-- Main Dashboard -->
    <div v-else class="flex min-h-screen flex-col lg:flex-row">
      <!-- Sidebar -->
      <aside class="w-full border-b border-slate-800/80 bg-slate-900/60 p-5 lg:w-64 lg:border-b-0 lg:border-r">
        <div class="mb-6 flex items-center gap-3">
          <div class="flex h-10 w-10 items-center justify-center rounded-xl bg-emerald-500/15 text-emerald-400">
            <Cpu class="h-5 w-5" />
          </div>
          <div>
            <h1 class="text-base font-bold tracking-tight text-white">MetaMCP</h1>
            <span class="inline-flex items-center gap-1 rounded bg-orange-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-orange-300">
              RUST · AXUM
            </span>
          </div>
        </div>

        <nav class="space-y-1">
          <button
            @click="activeTab = 'servers'"
            :class="activeTab === 'servers' ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30' : 'text-slate-400 hover:bg-slate-800/60 hover:text-slate-200 border-transparent'"
            class="flex w-full items-center justify-between rounded-lg border px-3 py-2 text-sm font-medium transition"
          >
            <span class="flex items-center gap-2.5"><Server class="h-4 w-4" /> Servidores MCP</span>
            <span class="rounded bg-slate-800 px-1.5 py-0.5 text-xs text-slate-300">{{ servers.length }}</span>
          </button>

          <button
            @click="activeTab = 'tools'"
            :class="activeTab === 'tools' ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30' : 'text-slate-400 hover:bg-slate-800/60 hover:text-slate-200 border-transparent'"
            class="flex w-full items-center justify-between rounded-lg border px-3 py-2 text-sm font-medium transition"
          >
            <span class="flex items-center gap-2.5"><Wrench class="h-4 w-4" /> Ferramentas</span>
            <span class="rounded bg-slate-800 px-1.5 py-0.5 text-xs text-slate-300">{{ tools.length }}</span>
          </button>

          <button
            @click="activeTab = 'endpoints'"
            :class="activeTab === 'endpoints' ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30' : 'text-slate-400 hover:bg-slate-800/60 hover:text-slate-200 border-transparent'"
            class="flex w-full items-center justify-between rounded-lg border px-3 py-2 text-sm font-medium transition"
          >
            <span class="flex items-center gap-2.5"><Terminal class="h-4 w-4" /> Endpoints MCP</span>
          </button>
        </nav>

        <div class="mt-8 rounded-xl border border-slate-800 bg-slate-950/60 p-3.5 text-xs space-y-2">
          <div class="flex items-center justify-between text-slate-400">
            <span>Uptime</span>
            <span class="font-mono text-slate-200">{{ formatUptime(health.uptime) }}</span>
          </div>
          <div class="flex items-center justify-between text-slate-400">
            <span>Online</span>
            <span class="font-semibold text-emerald-400">{{ health.serversHealthy }} / {{ health.serversTotal }}</span>
          </div>
          <div class="flex items-center justify-between text-slate-400">
            <span>Tools em Cache</span>
            <span class="font-semibold text-sky-400">{{ health.toolsTotal }}</span>
          </div>
        </div>

        <button
          v-if="token"
          @click="logout"
          class="mt-4 flex w-full items-center justify-center gap-2 rounded-lg border border-slate-800 px-3 py-2 text-xs text-slate-400 transition hover:border-slate-700 hover:text-slate-200"
        >
          <LogOut class="h-3.5 w-3.5" /> Trocar API Key
        </button>
      </aside>

      <!-- Main Content -->
      <main class="flex-1 p-6 lg:p-8">
        <header class="mb-6 flex flex-wrap items-center justify-between gap-4">
          <div>
            <h2 class="text-2xl font-bold text-white">
              {{ activeTab === "servers" ? "Servidores MCP Conectados" : activeTab === "tools" ? "Catálogo de Ferramentas" : "Endpoints Streamable HTTP" }}
            </h2>
            <p class="text-sm text-slate-400">
              Agregador unificado em Rust com PostgreSQL direto, cache concorrente e circuit-breaker.
            </p>
          </div>
          <div class="flex items-center gap-2.5">
            <button
              v-if="activeTab === 'servers'"
              @click="showAddModal = true"
              class="inline-flex items-center gap-2 rounded-lg border border-slate-700 bg-slate-900 px-3.5 py-2 text-sm font-medium text-slate-200 transition hover:bg-slate-800"
            >
              <Plus class="h-4 w-4" /> Adicionar MCP
            </button>
            <button
              @click="refreshCache"
              :disabled="loading"
              class="inline-flex items-center gap-2 rounded-lg bg-emerald-600 px-4 py-2 text-sm font-semibold text-white transition hover:bg-emerald-500 disabled:opacity-50"
            >
              <RefreshCw :class="loading ? 'animate-spin' : ''" class="h-4 w-4" />
              Atualizar Cache
            </button>
          </div>
        </header>

        <!-- Stats Strip -->
        <div class="mb-6 grid grid-cols-1 gap-4 sm:grid-cols-3">
          <div class="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
            <div class="flex items-center justify-between text-xs text-slate-400">
              <span>Servidores Ativos</span>
              <Activity class="h-4 w-4 text-emerald-400" />
            </div>
            <p class="mt-2 text-2xl font-bold text-white">{{ health.serversHealthy }} <span class="text-sm font-normal text-slate-500">/ {{ health.serversTotal }}</span></p>
          </div>
          <div class="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
            <div class="flex items-center justify-between text-xs text-slate-400">
              <span>Ferramentas Agregadas</span>
              <Layers class="h-4 w-4 text-sky-400" />
            </div>
            <p class="mt-2 text-2xl font-bold text-white">{{ health.toolsTotal }}</p>
          </div>
          <div class="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
            <div class="flex items-center justify-between text-xs text-slate-400">
              <span>Engine</span>
              <Cpu class="h-4 w-4 text-orange-400" />
            </div>
            <p class="mt-2 text-lg font-semibold text-slate-100">Rust Axum + PostgreSQL</p>
          </div>
        </div>

        <!-- Tab: Servers -->
        <section v-if="activeTab === 'servers'" class="grid gap-3">
          <div
            v-for="srv in servers"
            :key="srv.id"
            class="flex flex-col justify-between gap-4 rounded-xl border border-slate-800 bg-slate-900/70 p-4 transition hover:border-slate-700 sm:flex-row sm:items-center"
          >
            <div class="min-w-0 space-y-1">
              <div class="flex flex-wrap items-center gap-2">
                <span class="font-semibold text-white">{{ srv.name }}</span>
                <span class="rounded-md bg-slate-800 px-2 py-0.5 font-mono text-xs text-slate-300">{{ srv.namespace }}</span>
                <span class="rounded-md border border-slate-700 px-2 py-0.5 text-[11px] uppercase text-slate-400">{{ srv.transport }}</span>
                <span
                  v-if="srv.healthy"
                  class="inline-flex items-center gap-1 rounded-full bg-emerald-500/15 px-2.5 py-0.5 text-xs font-medium text-emerald-300"
                >
                  <CheckCircle2 class="h-3.5 w-3.5" /> Online · {{ srv.tools_count }} tools
                </span>
                <span
                  v-else
                  class="inline-flex items-center gap-1 rounded-full bg-amber-500/15 px-2.5 py-0.5 text-xs font-medium text-amber-300"
                >
                  <XCircle class="h-3.5 w-3.5" /> {{ srv.last_error || "Offline" }}
                </span>
              </div>
              <p class="truncate font-mono text-xs text-slate-400">{{ srv.url }}</p>
            </div>

            <div class="flex shrink-0 items-center gap-2">
              <button
                @click="toggleServer(srv)"
                :class="srv.enabled ? 'bg-emerald-600/20 text-emerald-300 border-emerald-500/30 hover:bg-emerald-600/30' : 'bg-slate-800 text-slate-400 border-slate-700 hover:text-slate-200'"
                class="rounded-lg border px-3 py-1.5 text-xs font-semibold transition"
              >
                {{ srv.enabled ? "Ativo" : "Desativado" }}
              </button>
              <button
                @click="deleteServer(srv)"
                title="Remover servidor"
                class="rounded-lg border border-slate-800 p-1.5 text-slate-500 transition hover:border-rose-500/40 hover:bg-rose-500/10 hover:text-rose-400"
              >
                <Trash2 class="h-4 w-4" />
              </button>
            </div>
          </div>

          <div v-if="servers.length === 0" class="rounded-xl border border-dashed border-slate-800 p-10 text-center text-sm text-slate-400">
            Nenhum servidor MCP HTTP/SSE encontrado. Clique em <strong>Adicionar MCP</strong> ou verifique o banco PostgreSQL.
          </div>
        </section>

        <!-- Tab: Tools -->
        <section v-if="activeTab === 'tools'" class="space-y-4">
          <div class="flex flex-wrap gap-3">
            <div class="relative flex-1 min-w-[240px]">
              <Search class="pointer-events-none absolute left-3 top-2.5 h-4 w-4 text-slate-500" />
              <input
                v-model="searchQuery"
                type="text"
                placeholder="Buscar ferramenta por nome ou descrição..."
                class="w-full rounded-lg border border-slate-800 bg-slate-900 py-2 pl-9 pr-3 text-sm text-white placeholder-slate-500 focus:border-emerald-500 focus:outline-none"
              />
            </div>
            <select
              v-model="selectedNamespace"
              class="rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-sm text-slate-200 focus:border-emerald-500 focus:outline-none"
            >
              <option value="all">Todos os namespaces ({{ tools.length }})</option>
              <option v-for="ns in namespaces" :key="ns" :value="ns">{{ ns }}</option>
            </select>
          </div>

          <div class="grid gap-3 md:grid-cols-2">
            <div
              v-for="t in filteredTools"
              :key="t.name"
              class="rounded-xl border border-slate-800 bg-slate-900/70 p-4"
            >
              <div class="flex items-center justify-between gap-2">
                <span class="truncate font-mono text-sm font-semibold text-emerald-300">{{ t.name }}</span>
                <span class="shrink-0 rounded bg-slate-800 px-2 py-0.5 text-[11px] text-slate-400">{{ t.namespace }}</span>
              </div>
              <p class="mt-1.5 line-clamp-2 text-xs text-slate-400">{{ t.description || "Sem descrição." }}</p>
            </div>
          </div>
        </section>

        <!-- Tab: Endpoints -->
        <section v-if="activeTab === 'endpoints'" class="space-y-4">
          <div class="rounded-xl border border-slate-800 bg-slate-900/70 p-5 space-y-3">
            <h3 class="text-sm font-semibold text-white">Endpoints Streamable HTTP Disponíveis</h3>
            <div class="space-y-2 font-mono text-xs">
              <div class="rounded-lg bg-slate-950 p-3 text-emerald-300">POST {{ originUrl }}/mcp</div>
              <div class="rounded-lg bg-slate-950 p-3 text-sky-300">POST {{ originUrl }}/metamcp/&lt;endpoint&gt;/mcp</div>
            </div>
            <p class="text-xs text-slate-400">
              Envie sua chave no cabeçalho <code class="text-slate-200">Authorization: Bearer &lt;API_KEY&gt;</code> ou <code class="text-slate-200">x-mcp-token: &lt;API_KEY&gt;</code>.
            </p>
          </div>
        </section>
      </main>
    </div>

    <!-- Modal Adicionar Servidor -->
    <div v-if="showAddModal" class="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4">
      <div class="w-full max-w-md rounded-2xl border border-slate-800 bg-slate-900 p-6 shadow-2xl space-y-4">
        <h3 class="text-lg font-bold text-white">Adicionar Servidor MCP HTTP</h3>
        <div class="space-y-3">
          <input v-model="newServer.name" placeholder="Nome (ex: vikunja)" class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white" />
          <input v-model="newServer.namespace" placeholder="Namespace (opcional, padrão = nome)" class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white" />
          <input v-model="newServer.url" placeholder="URL MCP (ex: http://servidor:3000/mcp)" class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white" />
          <input v-model="newServer.auth_header" type="password" placeholder="Bearer Token opcional" class="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white" />
        </div>
        <div class="flex justify-end gap-2 pt-2">
          <button @click="showAddModal = false" class="rounded-lg border border-slate-700 px-4 py-2 text-sm text-slate-300 hover:bg-slate-800">Cancelar</button>
          <button @click="addServer" class="rounded-lg bg-emerald-600 px-4 py-2 text-sm font-semibold text-white hover:bg-emerald-500">Salvar</button>
        </div>
      </div>
    </div>
  </div>
</template>
