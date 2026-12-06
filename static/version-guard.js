/* ==========================================================================
   KwDownload Decoupled Version & Hot-Update Guard (Pure Static Module)
   Shared by both Atelier (/atelier) and Classic (/) frontends.
   ========================================================================== */
(function () {
  "use strict";

  const DEFAULT_FRONTEND_VERSION = "v1.2.0";
  const DEFAULT_MIN_BACKEND_VERSION = "v1.0.0";

  const state = {
    frontendVersion: DEFAULT_FRONTEND_VERSION,
    minBackendVersion: DEFAULT_MIN_BACKEND_VERSION,
    backendVersion: null,
    minFrontendVersion: null,
    repo: "pjnssb/KwDownload",
    platform: "",
    arch: "",
    checkedOnce: false,
    modalMounted: false,
  };

  function getApiBase() {
    if (typeof window.KW_API_BASE === "string" && window.KW_API_BASE.trim()) {
      return window.KW_API_BASE.trim().replace(/\/+$/, "");
    }
    try {
      const saved = localStorage.getItem("kw_api_base");
      if (saved && saved.trim()) return saved.trim().replace(/\/+$/, "");
    } catch (_) {}
    return "";
  }

  function apiUrl(path) {
    const base = getApiBase();
    if (!base) return path;
    return `${base}${path.startsWith("/") ? path : "/" + path}`;
  }

  function parseSemver(raw) {
    const clean = String(raw || "").trim().replace(/^v/i, "");
    const [core, pre = ""] = clean.split("-", 2);
    const parts = core.split(".").map((n) => parseInt(n, 10));
    if (parts.length < 1 || Number.isNaN(parts[0])) return null;
    return {
      major: parts[0] || 0,
      minor: parts[1] || 0,
      patch: parts[2] || 0,
      pre,
    };
  }

  function compareSemver(a, b) {
    const pa = parseSemver(a);
    const pb = parseSemver(b);
    if (!pa || !pb) return 0;
    if (pa.major !== pb.major) return pa.major < pb.major ? -1 : 1;
    if (pa.minor !== pb.minor) return pa.minor < pb.minor ? -1 : 1;
    if (pa.patch !== pb.patch) return pa.patch < pb.patch ? -1 : 1;
    if (pa.pre === pb.pre) return 0;
    if (!pa.pre) return 1; // stable > prerelease
    if (!pb.pre) return -1;
    return pa.pre < pb.pre ? -1 : 1;
  }

  function escapeHtml(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  async function loadFrontendManifest() {
    try {
      const resp = await fetch(`./version.json?t=${Date.now()}`, { cache: "no-store" });
      if (resp.ok) {
        const data = await resp.json();
        if (data.frontend_version) state.frontendVersion = String(data.frontend_version);
        if (data.min_backend_version) state.minBackendVersion = String(data.min_backend_version);
      }
    } catch (_) {}
    return {
      frontendVersion: state.frontendVersion,
      minBackendVersion: state.minBackendVersion,
    };
  }

  function mountModalShell() {
    if (state.modalMounted) return;
    state.modalMounted = true;

    const style = document.createElement("style");
    style.id = "kw-vg-styles";
    style.textContent = `
      .kw-vg-backdrop {
        position: fixed; inset: 0; z-index: 9000;
        background: rgba(20, 18, 16, 0.58);
        backdrop-filter: blur(6px);
        display: none; place-items: center; padding: 20px;
        font-family: "HarmonyOS Sans SC", "PingFang SC", "Microsoft YaHei", system-ui, sans-serif;
      }
      .kw-vg-backdrop.open { display: grid; }
      .kw-vg-dialog {
        width: 100%; max-width: 560px;
        background: #FBF8F1; color: #1C1917;
        border: 1px solid rgba(28,25,23,0.18);
        border-radius: 14px;
        box-shadow: 0 24px 64px -16px rgba(0,0,0,0.34);
        overflow: hidden;
      }
      [data-theme="dark"] .kw-vg-dialog {
        background: #1B1B1F; color: #F2F2F5;
        border-color: rgba(255,255,255,0.14);
      }
      .kw-vg-head {
        padding: 18px 22px; border-bottom: 1px solid rgba(128,128,128,0.18);
        display: flex; align-items: center; justify-content: space-between; gap: 12px;
      }
      .kw-vg-head h3 { margin: 0; font-size: 18px; font-weight: 700; }
      .kw-vg-close {
        border: none; background: transparent; color: inherit; opacity: 0.65;
        font-size: 18px; cursor: pointer; padding: 4px 8px; border-radius: 6px;
      }
      .kw-vg-close:hover { opacity: 1; background: rgba(128,128,128,0.14); }
      .kw-vg-body { padding: 18px 22px; font-size: 13.5px; line-height: 1.65; display: flex; flex-direction: column; gap: 14px; }
      .kw-vg-grid {
        display: grid; grid-template-columns: 1fr 1fr; gap: 10px;
        padding: 12px 14px; border-radius: 10px;
        background: rgba(128,128,128,0.08);
        font-size: 12.5px;
      }
      .kw-vg-kv { display: flex; flex-direction: column; gap: 2px; }
      .kw-vg-kv span { opacity: 0.68; font-size: 11.5px; }
      .kw-vg-kv strong { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 13px; }
      .kw-vg-notes {
        max-height: 220px; overflow-y: auto; white-space: pre-wrap;
        padding: 12px 14px; border-radius: 10px;
        background: rgba(128,128,128,0.07);
        border: 1px solid rgba(128,128,128,0.14);
        font-size: 12.5px; line-height: 1.6;
      }
      .kw-vg-status {
        padding: 10px 13px; border-radius: 8px; font-size: 13px;
        background: rgba(184, 58, 42, 0.1); border-left: 3px solid #B83A2A;
      }
      .kw-vg-status.ok { background: rgba(46, 100, 80, 0.12); border-left-color: #2E6450; }
      .kw-vg-status.info { background: rgba(140, 104, 48, 0.12); border-left-color: #8C6830; }
      .kw-vg-check { display: flex; align-items: center; gap: 8px; font-size: 13px; cursor: pointer; }
      .kw-vg-foot {
        padding: 14px 22px; border-top: 1px solid rgba(128,128,128,0.18);
        display: flex; align-items: center; justify-content: flex-end; gap: 10px;
        background: rgba(128,128,128,0.04);
      }
      .kw-vg-btn {
        padding: 8px 16px; border-radius: 8px; font-size: 13px; font-weight: 600;
        border: 1px solid rgba(128,128,128,0.32); background: transparent; color: inherit; cursor: pointer;
      }
      .kw-vg-btn:disabled { opacity: 0.45; cursor: not-allowed; }
      .kw-vg-btn.primary { background: #B83A2A; border-color: #B83A2A; color: #FCF9F2; }
      .kw-vg-btn.primary:hover:not(:disabled) { background: #9E2E20; }
    `;
    document.head.appendChild(style);

    const wrap = document.createElement("div");
    wrap.id = "kwVersionGuardModal";
    wrap.className = "kw-vg-backdrop";
    wrap.setAttribute("role", "dialog");
    wrap.setAttribute("aria-modal", "true");
    wrap.innerHTML = `
      <div class="kw-vg-dialog">
        <div class="kw-vg-head">
          <h3 id="kwVgTitle">版本与更新</h3>
          <button type="button" class="kw-vg-close" id="kwVgCloseBtn" aria-label="关闭">✕</button>
        </div>
        <div class="kw-vg-body" id="kwVgBody"></div>
        <div class="kw-vg-foot" id="kwVgFoot"></div>
      </div>`;
    document.body.appendChild(wrap);

    wrap.addEventListener("click", (e) => {
      if (e.target === wrap && !wrap.dataset.blocking) closeModal();
    });
    document.getElementById("kwVgCloseBtn").addEventListener("click", () => closeModal());
  }

  function openModal({ title, bodyHtml, footHtml, blocking = false }) {
    mountModalShell();
    const wrap = document.getElementById("kwVersionGuardModal");
    wrap.dataset.blocking = blocking ? "1" : "";
    document.getElementById("kwVgCloseBtn").style.display = blocking ? "none" : "inline-block";
    document.getElementById("kwVgTitle").textContent = title;
    document.getElementById("kwVgBody").innerHTML = bodyHtml;
    document.getElementById("kwVgFoot").innerHTML = footHtml;
    wrap.classList.add("open");
  }

  function closeModal() {
    const wrap = document.getElementById("kwVersionGuardModal");
    if (wrap) wrap.classList.remove("open");
  }

  function updateVersionBadges() {
    const set = (id, val) => {
      const el = document.getElementById(id);
      if (el) el.textContent = val;
    };
    set("verBackendVal", state.backendVersion || "未知");
    set("verMinFrontendVal", state.minFrontendVersion || "未知");
    set("verFrontendVal", state.frontendVersion || DEFAULT_FRONTEND_VERSION);
    set("verMinBackendVal", state.minBackendVersion || DEFAULT_MIN_BACKEND_VERSION);
    set("verPlatformVal", state.platform ? `${state.platform}/${state.arch}` : "—");
  }

  async function waitForBackendRestart(expectedVersion = null, statusEl = null) {
    const maxAttempts = 45;
    for (let i = 1; i <= maxAttempts; i++) {
      await new Promise((r) => setTimeout(r, 1200));
      if (statusEl) {
        statusEl.textContent = `正在等待新版后端重启就绪（${i}/${maxAttempts}）...`;
      }
      try {
        const resp = await fetch(apiUrl(`/api/version?t=${Date.now()}`), { cache: "no-store" });
        if (!resp.ok) continue;
        const data = await resp.json();
        if (data.status === "success" && data.backend_version) {
          if (!expectedVersion || data.backend_version === expectedVersion || i >= 3) {
            state.backendVersion = data.backend_version;
            state.minFrontendVersion = data.min_frontend_version;
            return data;
          }
        }
      } catch (_) {}
    }
    return null;
  }

  // Trigger frontend-only update via backend
  async function runFrontendUpdate(targetTag = "") {
    const statusBox = document.getElementById("kwVgProgress");
    const actionBtn = document.getElementById("kwVgConfirmBtn");
    if (actionBtn) actionBtn.disabled = true;
    if (statusBox) {
      statusBox.className = "kw-vg-status info";
      statusBox.style.display = "block";
      statusBox.textContent = "正在从 GitHub Releases 下载匹配的前端静态包并解压替换...";
    }
    try {
      const resp = await fetch(apiUrl("/api/update/frontend"), {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(targetTag ? { target_tag: targetTag } : {}),
      });
      const data = await resp.json();
      if (data.status === "success") {
        if (statusBox) {
          statusBox.className = "kw-vg-status ok";
          statusBox.textContent = data.message || `前端已更新至 ${data.updated_version || "最新版本"}，请刷新页面生效。`;
        }
        document.getElementById("kwVgFoot").innerHTML = `
          <button type="button" class="kw-vg-btn primary" id="kwVgReloadBtn">立即刷新页面</button>`;
        document.getElementById("kwVgReloadBtn").onclick = () => location.reload();
      } else {
        throw new Error(data.message || "前端更新失败");
      }
    } catch (err) {
      if (statusBox) {
        statusBox.className = "kw-vg-status";
        statusBox.textContent = `前端更新失败：${err.message}`;
      }
      if (actionBtn) actionBtn.disabled = false;
    }
  }

  // Trigger backend update (+ auto-linked frontend update if incompatible)
  async function runBackendOrLinkedUpdate({ targetTag = "", forceFrontend = false, endpoint = "/api/update/apply" } = {}) {
    const statusBox = document.getElementById("kwVgProgress");
    const actionBtn = document.getElementById("kwVgConfirmBtn");
    if (actionBtn) actionBtn.disabled = true;
    if (statusBox) {
      statusBox.className = "kw-vg-status info";
      statusBox.style.display = "block";
      statusBox.textContent = "正在下载新版程序包、校验完整性并检查前后端兼容性...";
    }
    try {
      const resp = await fetch(apiUrl(endpoint), {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          ...(targetTag ? { target_tag: targetTag } : {}),
          force_frontend: Boolean(forceFrontend),
        }),
      });
      const data = await resp.json();
      if (data.status !== "success") {
        throw new Error(data.message || "更新失败");
      }

      const feNote = data.frontend_updated
        ? `前端已同步更新至 ${data.frontend_version || "最新版"}`
        : "本地前端仍与新版后端兼容，已保留原前端不动";

      if (data.restarting) {
        if (statusBox) {
          statusBox.className = "kw-vg-status info";
          statusBox.textContent = `${data.message || "下载完成"}（${feNote}）。后端正在替换进程并重启...`;
        }
        const restarted = await waitForBackendRestart(data.backend_version || null, statusBox);
        if (restarted) {
          if (statusBox) {
            statusBox.className = "kw-vg-status ok";
            statusBox.textContent = `更新完成！后端已重启至 ${restarted.backend_version}（${feNote}）。`;
          }
          document.getElementById("kwVgFoot").innerHTML = `
            <button type="button" class="kw-vg-btn primary" id="kwVgReloadBtn">刷新页面</button>`;
          document.getElementById("kwVgReloadBtn").onclick = () => location.reload();
        } else {
          if (statusBox) {
            statusBox.className = "kw-vg-status info";
            statusBox.textContent = `后端已触发重启（${feNote}），若页面未自动恢复，请手动刷新或重新启动程序。`;
          }
          document.getElementById("kwVgFoot").innerHTML = `
            <button type="button" class="kw-vg-btn primary" id="kwVgReloadBtn">刷新页面</button>`;
          document.getElementById("kwVgReloadBtn").onclick = () => location.reload();
        }
      } else {
        if (statusBox) {
          statusBox.className = "kw-vg-status ok";
          statusBox.textContent = data.message || `更新完成（${feNote}）。`;
        }
        document.getElementById("kwVgFoot").innerHTML = `
          <button type="button" class="kw-vg-btn primary" id="kwVgReloadBtn">刷新页面</button>`;
        document.getElementById("kwVgReloadBtn").onclick = () => location.reload();
      }
    } catch (err) {
      if (statusBox) {
        statusBox.className = "kw-vg-status";
        statusBox.textContent = `更新失败：${err.message}`;
      }
      if (actionBtn) actionBtn.disabled = false;
    }
  }

  // Runtime bidirectional SemVer compatibility check
  async function checkCompatibility({ silentOnOk = true } = {}) {
    await loadFrontendManifest();
    try {
      const resp = await fetch(apiUrl("/api/version"), {
        headers: { "X-Frontend-Version": state.frontendVersion },
        cache: "no-store",
      });
      if (!resp.ok) return null;
      const data = await resp.json();
      if (data.status !== "success") return null;

      state.backendVersion = data.backend_version;
      state.minFrontendVersion = data.min_frontend_version;
      state.repo = data.repo || state.repo;
      state.platform = data.platform || "";
      state.arch = data.arch || "";
      updateVersionBadges();

      const frontendTooOld =
        compareSemver(state.frontendVersion, state.minFrontendVersion) < 0;
      const backendTooOld =
        compareSemver(state.backendVersion, state.minBackendVersion) < 0;

      if (frontendTooOld) {
        openModal({
          title: "前端版本过旧，需要更新",
          blocking: true,
          bodyHtml: `
            <div class="kw-vg-status">
              当前前端版本 <strong>${escapeHtml(state.frontendVersion)}</strong> 低于后端最低兼容要求
              <strong>${escapeHtml(state.minFrontendVersion)}</strong>，部分接口或功能可能无法正常工作。
            </div>
            <div class="kw-vg-grid">
              <div class="kw-vg-kv"><span>当前前端版本</span><strong>${escapeHtml(state.frontendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>后端最低要求前端</span><strong>${escapeHtml(state.minFrontendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>当前后端版本</span><strong>${escapeHtml(state.backendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>更新方式</span><strong>自动拉取并解压前端包</strong></div>
            </div>
            <div id="kwVgProgress" class="kw-vg-status info" style="display:none;"></div>`,
          footHtml: `
            <button type="button" class="kw-vg-btn" id="kwVgSkipBtn">稍后再说</button>
            <button type="button" class="kw-vg-btn primary" id="kwVgConfirmBtn">立即更新前端</button>`,
        });
        document.getElementById("kwVgSkipBtn").onclick = closeModal;
        document.getElementById("kwVgConfirmBtn").onclick = () => runFrontendUpdate();
      } else if (backendTooOld) {
        openModal({
          title: "后端版本过旧，需要更新",
          blocking: true,
          bodyHtml: `
            <div class="kw-vg-status">
              当前后端版本 <strong>${escapeHtml(state.backendVersion)}</strong> 低于当前前端最低要求
              <strong>${escapeHtml(state.minBackendVersion)}</strong>，需要升级后端程序以提供完整接口支持。
            </div>
            <div class="kw-vg-grid">
              <div class="kw-vg-kv"><span>当前后端版本</span><strong>${escapeHtml(state.backendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>前端最低要求后端</span><strong>${escapeHtml(state.minBackendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>当前前端版本</span><strong>${escapeHtml(state.frontendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>更新方式</span><strong>后端自动下载替换并重启</strong></div>
            </div>
            <div id="kwVgProgress" class="kw-vg-status info" style="display:none;"></div>`,
          footHtml: `
            <button type="button" class="kw-vg-btn" id="kwVgSkipBtn">稍后再说</button>
            <button type="button" class="kw-vg-btn primary" id="kwVgConfirmBtn">立即更新后端</button>`,
        });
        document.getElementById("kwVgSkipBtn").onclick = closeModal;
        document.getElementById("kwVgConfirmBtn").onclick = () =>
          runBackendOrLinkedUpdate({ endpoint: "/api/update/backend" });
      } else if (!silentOnOk) {
        openModal({
          title: "前后端版本兼容正常",
          bodyHtml: `
            <div class="kw-vg-status ok">当前前后端版本完全兼容，无需强制更新。</div>
            <div class="kw-vg-grid">
              <div class="kw-vg-kv"><span>后端版本</span><strong>${escapeHtml(state.backendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>后端最低兼容前端</span><strong>${escapeHtml(state.minFrontendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>前端版本</span><strong>${escapeHtml(state.frontendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>前端最低兼容后端</span><strong>${escapeHtml(state.minBackendVersion)}</strong></div>
            </div>`,
          footHtml: `<button type="button" class="kw-vg-btn primary" id="kwVgOkBtn">知道了</button>`,
        });
        document.getElementById("kwVgOkBtn").onclick = closeModal;
      }

      return data;
    } catch (_) {
      return null;
    }
  }

  // Active "Check for Updates" dialog (independent of minimum compatibility)
  async function checkForUpdates() {
    await loadFrontendManifest();
    openModal({
      title: "检查软件更新",
      bodyHtml: `<div class="kw-vg-status info">正在向 GitHub Releases 查询最新版本信息...</div>`,
      footHtml: `<button type="button" class="kw-vg-btn" id="kwVgCancelBtn">关闭</button>`,
    });
    document.getElementById("kwVgCancelBtn").onclick = closeModal;

    try {
      const resp = await fetch(
        apiUrl(`/api/update/check?frontend_version=${encodeURIComponent(state.frontendVersion)}`),
        { cache: "no-store" }
      );
      const data = await resp.json();
      if (data.status !== "success") {
        throw new Error(data.message || "无法获取 GitHub Releases 信息");
      }

      state.backendVersion = data.current_backend_version || state.backendVersion;
      state.minFrontendVersion = data.current_min_frontend_version || state.minFrontendVersion;
      updateVersionBadges();

      const hasUpdate = Boolean(data.has_backend_update || data.has_frontend_update);
      const latestTag = data.latest_version || "未知";
      const latestMinFe = data.latest_min_frontend_version || "v1.0.0";
      const feRequired = Boolean(data.frontend_required_for_latest);
      const notes = (data.release_notes || "").trim() || "（该版本未填写更新说明）";

      if (!hasUpdate) {
        openModal({
          title: "当前已是最新版本",
          bodyHtml: `
            <div class="kw-vg-status ok">
              当前后端（${escapeHtml(data.current_backend_version)}）与前端（${escapeHtml(state.frontendVersion)}）均为最新稳定版本。
            </div>
            <div class="kw-vg-grid">
              <div class="kw-vg-kv"><span>当前后端</span><strong>${escapeHtml(data.current_backend_version)}</strong></div>
              <div class="kw-vg-kv"><span>当前前端</span><strong>${escapeHtml(state.frontendVersion)}</strong></div>
              <div class="kw-vg-kv"><span>最新 Release</span><strong>${escapeHtml(latestTag)}</strong></div>
              <div class="kw-vg-kv"><span>目标平台</span><strong>${escapeHtml(data.platform || "")}/${escapeHtml(data.arch || "")}</strong></div>
            </div>
            <div class="kw-vg-notes">${escapeHtml(notes)}</div>`,
          footHtml: `
            ${data.release_url ? `<a class="kw-vg-btn" href="${escapeHtml(data.release_url)}" target="_blank" rel="noopener" style="text-decoration:none;">查看 GitHub Release</a>` : ""}
            <button type="button" class="kw-vg-btn primary" id="kwVgDoneBtn">关闭</button>`,
        });
        document.getElementById("kwVgDoneBtn").onclick = closeModal;
        return;
      }

      const linkageTip = feRequired
        ? `新版后端要求前端 ≥ <strong>${escapeHtml(latestMinFe)}</strong>（当前前端 ${escapeHtml(state.frontendVersion)}），更新后端时将<strong>自动联动下载替换前端包</strong>。`
        : data.has_backend_update
        ? `新版后端最低兼容前端 <strong>${escapeHtml(latestMinFe)}</strong>，当前前端 <strong>${escapeHtml(state.frontendVersion)}</strong> 依然兼容！默认仅热更新后端，前端保留不动。`
        : `仅前端存在新版本（${escapeHtml(data.latest_frontend_version || latestTag)}），可独立热更新前端资源，无需重启后端。`;

      const onlyFrontendUpdate = !data.has_backend_update && data.has_frontend_update;

      openModal({
        title: `发现新版本 ${latestTag}`,
        bodyHtml: `
          <div class="kw-vg-status info">${linkageTip}</div>
          <div class="kw-vg-grid">
            <div class="kw-vg-kv"><span>后端版本</span><strong>${escapeHtml(data.current_backend_version)} → ${escapeHtml(data.latest_backend_version || latestTag)}</strong></div>
            <div class="kw-vg-kv"><span>前端版本</span><strong>${escapeHtml(state.frontendVersion)} → ${escapeHtml(data.latest_frontend_version || latestTag)}</strong></div>
            <div class="kw-vg-kv"><span>新版最低前端要求</span><strong>${escapeHtml(latestMinFe)}</strong></div>
            <div class="kw-vg-kv"><span>发布时间</span><strong>${escapeHtml((data.published_at || "").slice(0, 10) || "—")}</strong></div>
          </div>
          <div>
            <div style="font-size:12px; opacity:0.7; margin-bottom:6px;">更新日志（Release Notes）</div>
            <div class="kw-vg-notes">${escapeHtml(notes)}</div>
          </div>
          ${
            !onlyFrontendUpdate && !feRequired && data.has_frontend_update
              ? `<label class="kw-vg-check"><input type="checkbox" id="kwVgForceFeCheck" /><span>即使当前前端仍兼容，也一并更新到最新前端界面（${escapeHtml(data.latest_frontend_version || latestTag)}）</span></label>`
              : ""
          }
          <div id="kwVgProgress" class="kw-vg-status info" style="display:none;"></div>`,
        footHtml: `
          ${data.release_url ? `<a class="kw-vg-btn" href="${escapeHtml(data.release_url)}" target="_blank" rel="noopener" style="text-decoration:none;">GitHub 详情</a>` : ""}
          <button type="button" class="kw-vg-btn" id="kwVgLaterBtn">暂不更新</button>
          <button type="button" class="kw-vg-btn primary" id="kwVgConfirmBtn">${onlyFrontendUpdate ? "更新前端" : "立即更新"}</button>`,
      });

      document.getElementById("kwVgLaterBtn").onclick = closeModal;
      document.getElementById("kwVgConfirmBtn").onclick = () => {
        if (onlyFrontendUpdate) {
          runFrontendUpdate(latestTag);
        } else {
          const forceFe = Boolean(document.getElementById("kwVgForceFeCheck")?.checked);
          runBackendOrLinkedUpdate({
            targetTag: latestTag,
            forceFrontend: forceFe,
            endpoint: "/api/update/apply",
          });
        }
      };
    } catch (err) {
      openModal({
        title: "检查更新失败",
        bodyHtml: `<div class="kw-vg-status">无法查询 GitHub Releases：${escapeHtml(err.message)}</div>`,
        footHtml: `<button type="button" class="kw-vg-btn primary" id="kwVgErrCloseBtn">关闭</button>`,
      });
      document.getElementById("kwVgErrCloseBtn").onclick = closeModal;
    }
  }

  function bindGlobalTriggers() {
    document.querySelectorAll("[data-check-update]").forEach((btn) => {
      if (btn.dataset.vgBound) return;
      btn.dataset.vgBound = "1";
      btn.addEventListener("click", () => checkForUpdates());
    });
  }

  window.KwVersionGuard = {
    get state() {
      return state;
    },
    getApiBase,
    apiUrl,
    parseSemver,
    compareSemver,
    loadFrontendManifest,
    checkCompatibility,
    checkForUpdates,
    runFrontendUpdate,
    runBackendOrLinkedUpdate,
  };

  document.addEventListener("DOMContentLoaded", () => {
    bindGlobalTriggers();
    if (!state.checkedOnce) {
      state.checkedOnce = true;
      checkCompatibility({ silentOnOk: true });
    }
  });
})();
