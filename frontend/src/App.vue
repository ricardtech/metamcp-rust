<script setup lang="ts">
import { onMounted, ref } from "vue";

interface ServerStatus {
  id: string;
  name: string;
  namespace: string;
  url: string;
  enabled: boolean;
  healthy: boolean;
  tools_count: number;
  last_error?: string;
}

const servers = ref<ServerStatus[]>([]);
const toolsCount = ref(0);
const loading = ref(false);
const token = ref(localStorage.getItem("metamcp_token") || "");

async function apiFetch(path: string, init: RequestInit = {}) {
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    ...(token.value ? { "x-mcp-token": token.value } : {}),
  };
  return fetch(path, { ...init, headers });
}

async function loadAll() {
  loading.value = true;
  try {
    const [srvRes, healthRes] = await Promise.all([apiFetch("/api/servers"), fetch("/health")]);
    if (srvRes.ok) servers.value = await srvRes.json();
    if (healthRes.ok) {
      const h = await healthRes.json();
      toolsCount.value = h.toolsTotal || 0;
    }
  } finally {
    loading.value = false;
  }
}

async function toggleServer(srv: ServerStatus) {
  await apiFetch(`/api/servers/${srv.id}/toggle`, {
    method: "POST",
    body: JSON.stringify({ enabled: !srv.enabled }),
  });
  await loadAll();
}

async function refreshCache() {
  await apiFetch("/api/refresh", { method: "POST" });
  await loadAll();
}

function saveToken() {
  localStorage.setItem("metamcp_token", token.value);
  loadAll();
}

onMounted(loadAll);
</script>

<template>
  <main class="mx-auto max-w-5xl p-6 space-y-6">
    <header class="flex flex-wrap items-center justify-between gap-4 border-b border-slate-800 pb-4">
      <div>
        <h1 class="text-2xl font-bold text-emerald-400">MetaMCP Rust Gateway</h1>
        <p class="text-sm text-slate-400">Agregador MCP Streamable HTTP · {{ toolsCount }} ferramentas em cache</p>
      </div>
      <div class="flex items-center gap-2">
        <input
          v-model="token"
          type="password"
          placeholder="x-mcp-token"
          class="rounded border border-slate-700 bg-slate-900 px-3 py-1.5 text-sm"
        />
        <button @click="saveToken" class="rounded bg-slate-800 px-3 py-1.5 text-sm hover:bg-slate-700">
          Autenticar
        </button>
        <button
          @click="refreshCache"
          :disabled="loading"
          class="rounded bg-emerald-600 px-3 py-1.5 text-sm font-medium hover:bg-emerald-500 disabled:opacity-50"
        >
          Atualizar Cache
        </button>
      </div>
    </header>

    <section class="grid gap-3">
      <div
        v-for="srv in servers"
        :key="srv.id"
        class="flex items-center justify-between rounded-lg border border-slate-800 bg-slate-900/70 p-4"
      >
        <div>
          <div class="flex items-center gap-2">
            <span class="font-semibold">{{ srv.name }}</span>
            <span class="rounded bg-slate-800 px-2 py-0.5 text-xs text-slate-300">{{ srv.namespace }}</span>
            <span
              :class="srv.healthy ? 'text-emerald-400' : 'text-amber-400'"
              class="text-xs font-medium"
            >
              {{ srv.healthy ? `Online (${srv.tools_count} tools)` : srv.last_error || "Offline" }}
            </span>
          </div>
          <p class="mt-1 text-xs text-slate-400">{{ srv.url }}</p>
        </div>
        <button
          @click="toggleServer(srv)"
          :class="srv.enabled ? 'bg-emerald-700 hover:bg-emerald-600' : 'bg-slate-700 hover:bg-slate-600'"
          class="rounded px-3 py-1.5 text-xs font-medium"
        >
          {{ srv.enabled ? "Ativo" : "Desativado" }}
        </button>
      </div>
    </section>
  </main>
</template>
