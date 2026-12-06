/* ==========================================================================
   乐笺 · Sonic Atelier — Frontend Application & Formal-Beauty Lyric Engine
   ========================================================================== */
(function () {
  "use strict";

  // --------------------------------------------------------------------------
  // State & Persisted Preferences
  // --------------------------------------------------------------------------
  const STORAGE = {
    UI_MODE: "kw_ui_mode",
    QUALITY: "kw_atelier_quality",
    PLAY_QUALITY: "kw_atelier_play_quality",
    ELRC: "kw_atelier_elrc",
    EMBED: "kw_atelier_embed",
    ASK_ELRC: "kw_atelier_ask_elrc",
    AI_CONFIG: "kw_atelier_ai_config",
  };

  function loadSavedAiConfig() {
    const defaults = {
      protocol: "openai_images",
      baseUrl: "",
      apiKey: "",
      model: "gpt-image-1",
      size: "auto",
      genMode: "full_card",
      style: "auto",
      useCoverRef: false,
    };
    try {
      const raw = localStorage.getItem(STORAGE.AI_CONFIG);
      if (!raw) return defaults;
      const parsed = JSON.parse(raw);
      return { ...defaults, ...(parsed && typeof parsed === "object" ? parsed : {}) };
    } catch (_) {
      return defaults;
    }
  }

  const state = {
    activeTab: "search",
    searchKeyword: "",
    searchPage: 1,
    searchTracks: [],
    selectedSearchTracks: new Map(), // trackKey -> track
    playlists: [],
    selectedPlaylistId: null,
    playlistTracks: [],
    selectedPlaylistTracks: new Map(), // trackKey -> track
    localScope: "all",
    localAssets: [],
    downloadQueue: new Map(), // taskId -> task info
    queuePoller: null,
    pendingDownloadTracks: [], // array of 1 or N tracks
    pendingDownloadSource: null, // "search" | "playlist" | null
    pendingModalElrc: true,
    embedTargetAsset: null,
    forgeTrack: null,
    qrPollTimer: null,
    qrKey: null,

    // Playback state
    currentTrack: null,
    isPlaying: false,
    switchingQuality: false,
    playbackLyrics: [], // [{time, duration, text, words:[{start,end,text}]}]
    playbackIsKrc: false,
    activeLyricIndex: -1,
    karaokeRaf: null,

    // Preferences
    prefs: {
      quality: localStorage.getItem(STORAGE.QUALITY) || "flac",
      playQuality: localStorage.getItem(STORAGE.PLAY_QUALITY) || "320",
      elrc: localStorage.getItem(STORAGE.ELRC) !== "false",
      embed: localStorage.getItem(STORAGE.EMBED) !== "false",
      askElrc: localStorage.getItem(STORAGE.ASK_ELRC) !== "false",
    },

    // Lyric Card Studio State
    studio: {
      stageMode: "canvas", // "canvas" | "ai"
      template: "letterpress",
      ratio: "3:4",
      palette: "auto",
      align: "left",
      font: "serif",
      fontSize: 54,
      lineHeight: 1.72,
      marginPct: 11,
      grain: 35,
      exportScale: 1,
      title: "山河入梦",
      artist: "乐笺典藏",
      note: "",
      sealText: "乐笺",
      coverStyle: "square",
      showSeal: true,
      showWave: true,
      showDate: true,
      showQuoteMark: true,
      coverUrl: "",
      coverImg: null,
      aiBgUrl: "",
      aiBgImg: null,
      aiBgDim: 58,
      aiGenerating: false,
      aiAbortController: null,
      aiHistory: [], // [{ id, url, dataUrl, mode, model, style, ratio, prompt }]
      aiActiveId: null,
      aiConfig: loadSavedAiConfig(),
      extractedColors: {
        bg: "#261E1B",
        bgAlt: "#452D24",
        accent: "#C85A3F",
        soft: "#E7C4A8",
        ink: "#FBF6EE",
      },
      sourceLines: [], // [{text, time}]
      selectedIndices: new Set(),
      heroIndex: -1, // index within displayed lines (0-based)
      customLines: [
        "山河远阔，人间烟火",
        "无一是你，无一不是你",
        "把未说完的旋律折进信笺",
        "待晚风翻阅下一页",
      ],
    },
  };

  // Offscreen grain tile cache
  let cachedGrainCanvas = null;

  // --------------------------------------------------------------------------
  // DOM Helpers & Toast
  // --------------------------------------------------------------------------
  const $ = (id) => document.getElementById(id);

  function showToast(message, type = "info", duration = 3200) {
    const stack = $("toastStack");
    const el = document.createElement("div");
    el.className = `toast ${type}`;
    el.textContent = message;
    stack.appendChild(el);
    setTimeout(() => {
      el.style.opacity = "0";
      el.style.transform = "translateX(14px)";
      el.style.transition = "all 0.22s ease";
      setTimeout(() => el.remove(), 240);
    }, duration);
  }

  function escapeHtml(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function formatDuration(sec) {
    const s = Math.max(0, Math.floor(Number(sec) || 0));
    const m = Math.floor(s / 60);
    const r = s % 60;
    return `${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}`;
  }

  function resolveApiUrl(url) {
    return window.KwVersionGuard ? window.KwVersionGuard.apiUrl(url) : url;
  }

  async function apiJson(url, options = {}) {
    const headers = new Headers(options.headers || {});
    if (window.KwVersionGuard?.state?.frontendVersion) {
      headers.set("X-Frontend-Version", window.KwVersionGuard.state.frontendVersion);
    }
    const resp = await fetch(resolveApiUrl(url), { ...options, headers });
    return resp.json();
  }

  async function apiPost(url, payload = {}) {
    return apiJson(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  }

  // --------------------------------------------------------------------------
  // KuGou Track Normalization (resilient across search v3, v6 & playlists)
  // --------------------------------------------------------------------------
  function normalizeTrack(raw, idx = 0) {
    const rawFilename = raw.filename || raw.FileName || raw.name || "";
    let songname =
      raw.title ||
      raw.songname ||
      raw.SongName ||
      raw.audio_name ||
      raw.ori_audio_name ||
      "";
    let singername =
      raw.artist ||
      raw.singer ||
      raw.singername ||
      raw.singer_name ||
      raw.SingerName ||
      raw.author_name ||
      "";

    if ((!songname || !singername) && rawFilename.includes(" - ")) {
      const parts = rawFilename.split(" - ");
      if (!singername) singername = parts[0].trim();
      if (!songname) songname = parts.slice(1).join(" - ").replace(/\.(mp3|flac|m4a|wav|ogg|aac|mkv)$/i, "").trim();
    }
    if (!songname) songname = rawFilename || "未知歌曲";
    if (!singername) singername = "未知歌手";

    const hash128 = raw.hash || raw.filehash || raw.FileHash || raw.audio_info?.hash || "";
    const hash320 =
      raw.hqhash ||
      raw["320hash"] ||
      raw.HQFileHash ||
      raw.hash_320 ||
      raw.trans_param?.ogg_320_hash ||
      raw.audio_info?.hash_320 ||
      "";
    const hashFlac =
      raw.sqhash ||
      raw.sq_hash ||
      raw.SQFileHash ||
      raw.hash_flac ||
      raw.trans_param?.sq_hash ||
      raw.audio_info?.hash_flac ||
      "";
    const hashHigh =
      raw.high_hash ||
      raw.ResFileHash ||
      raw.hash_high ||
      raw.audio_info?.hash_high ||
      "";

    const albumId = raw.album_id || raw.albumid || raw.AlbumID || 0;
    const albumAudioId =
      raw.album_audio_id ||
      raw.album_audioid ||
      raw.mixsongid ||
      raw.Audioid ||
      raw.audio_id ||
      0;
    const albumName =
      raw.album_name || raw.albumname || raw.AlbumName || raw.album || raw.remark || "";

    let duration =
      Number(raw.duration || raw.Duration || raw.timelen || 0);
    if (duration > 10000) duration = Math.round(duration / 1000);

    let cover =
      raw.imgurl ||
      raw.img_url ||
      raw.cover ||
      raw.pic ||
      raw.trans_param?.union_cover ||
      raw.trans_param?.cover ||
      raw.sizable_cover ||
      raw.album_sizable_cover ||
      raw.album_img ||
      raw.web_albumpic_short ||
      raw.hts_MVPIC ||
      raw.MVPIC ||
      raw.img ||
      "";
    if (cover && typeof cover === "string") {
      cover = cover
        .trim()
        .replace(/\{size\}/gi, "400")
        .replace(/\{width\}/gi, "400")
        .replace(/\{height\}/gi, "400");
      if (cover.startsWith("//")) cover = `https:${cover}`;
      else if (!/^https?:\/\//i.test(cover)) cover = "";
    } else {
      cover = "";
    }

    return {
      idx,
      songname,
      singername,
      album_name: albumName,
      album_id: albumId,
      album_audio_id: albumAudioId,
      duration,
      hash: hash128 || hash320 || hashFlac,
      standard_hash: hash128 || hash320 || hashFlac,
      hash_320: hash320,
      hash_flac: hashFlac,
      hash_high: hashHigh,
      cover,
      raw,
    };
  }

  function pickHashForQuality(track, quality) {
    const opt = QUALITY_BY_VALUE[quality];
    const keys = opt ? opt.hashKeys : ["standard_hash", "hash"];
    for (const key of keys) {
      if (track[key]) return track[key];
    }
    return "";
  }

  // --------------------------------------------------------------------------
  // Navigation & UI Mode Switcher
  // --------------------------------------------------------------------------
  const QUALITY_LABELS = {
    flac: "FLAC 无损",
    high: "Hi-Res / HQ",
    super: "臻品 SUPER",
    "320": "320K 高品",
    "128": "128K 标准",
    magic_acappella: "伴奏分离",
  };

  const QUALITY_SHORT_TAGS = {
    flac: "FLAC",
    high: "Hi-Res",
    super: "臻品",
    "320": "320K",
    "128": "128K",
    magic_acappella: "伴奏分离",
  };

  // Ordered download-quality options, shared by every quality dropdown in the UI.
  // "hashKey" names the track field holding that tier's file hash (null = standard).
  const QUALITY_OPTIONS = [
    { value: "flac", label: "FLAC 无损音质", hint: "无损音质，文件较大，可能需要账号权限", hashKeys: ["hash_flac", "hash_320", "standard_hash", "hash"] },
    { value: "high", label: "Hi-Res / 高品 HQ", hint: "增强音质，可能需要账号权限", hashKeys: ["hash_high", "hash_flac", "hash_320", "standard_hash", "hash"] },
    { value: "super", label: "臻品 SUPER", hint: "臻品音质，可能需要账号权限", hashKeys: ["hash_flac", "hash_320", "standard_hash", "hash"] },
    { value: "320", label: "320k HQ 高品质", hint: "高品音质，兼容性与体积平衡", hashKeys: ["hash_320", "standard_hash", "hash"] },
    { value: "128", label: "128k 标准 MP3", hint: "标准音质，最稳定、体积最小", hashKeys: ["standard_hash", "hash", "hash_320", "hash_flac"] },
    { value: "magic_acappella", label: "伴奏分离（纯人声 + 伴奏）", hint: "实验功能，下载为 MKV，含人声与伴奏两条音轨", hashKeys: ["hash_flac", "hash_320", "standard_hash", "hash"] },
  ];

  const QUALITY_BY_VALUE = Object.fromEntries(QUALITY_OPTIONS.map((q) => [q.value, q]));

  function qualityLabel(value) {
    return QUALITY_LABELS[value] || value;
  }

  function fillQualitySelect(selectEl, selected) {
    if (!selectEl) return;
    selectEl.innerHTML = QUALITY_OPTIONS.map(
      (q) => `<option value="${q.value}">${escapeHtml(q.label)}</option>`
    ).join("");
    selectEl.value = QUALITY_BY_VALUE[selected] ? selected : "flac";
  }

  // Sync every download-quality dropdown (search header, playlist header, download modal).
  function syncDownloadQualitySelects() {
    ["searchDownloadQualitySelect", "playlistDownloadQualitySelect", "dlModalQualitySelect"].forEach((id) => {
      const el = $(id);
      if (!el) return;
      if (!el.options.length) fillQualitySelect(el, state.prefs.quality);
      el.value = QUALITY_BY_VALUE[state.prefs.quality] ? state.prefs.quality : "flac";
    });
  }

  function applyDownloadQuality(value, { silent = false } = {}) {
    if (!QUALITY_BY_VALUE[value]) return;
    if (state.prefs.quality === value) {
      syncDownloadQualitySelects();
      return;
    }
    state.prefs.quality = value;
    savePrefs();
    if (!silent) showToast(`默认下载音质已设为：${qualityLabel(value)}`, "success");
  }

  function switchTab(tabName) {
    state.activeTab = tabName;
    document.querySelectorAll(".nav-tab").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.tab === tabName);
    });
    document.querySelectorAll(".view-panel").forEach((panel) => {
      panel.classList.toggle("active", panel.id === `view-${tabName}`);
    });

    if (tabName === "playlist" && state.playlists.length === 0) {
      loadUserPlaylists();
    } else if (tabName === "library") {
      loadLocalAssets();
    } else if (tabName === "account") {
      refreshAccountAndPaths();
    } else if (tabName === "studio") {
      renderLyricCard();
    }
    syncSelectionUI();
  }

  function syncPrefsUI() {
    const qLabel = QUALITY_LABELS[state.prefs.quality] || state.prefs.quality;
    if ($("activeQualityBadge")) {
      $("activeQualityBadge").textContent = state.prefs.askElrc
        ? `弹窗确认 · ${qLabel}`
        : `直下 · ${qLabel}`;
    }
    if ($("activeLyricFmtBadge")) {
      $("activeLyricFmtBadge").textContent = state.prefs.elrc ? "eLRC 逐字" : "LRC 逐句";
    }
    syncDownloadQualitySelects();
    syncPlayQualityUI();
  }

  function syncPlayQualityUI() {
    const pq = state.prefs.playQuality || "320";
    if ($("dockPlayQualitySelect")) $("dockPlayQualitySelect").value = pq;
    if ($("karaokePlayQualitySelect")) $("karaokePlayQualitySelect").value = pq;
  }

  function savePrefs() {
    localStorage.setItem(STORAGE.QUALITY, state.prefs.quality);
    localStorage.setItem(STORAGE.PLAY_QUALITY, state.prefs.playQuality);
    localStorage.setItem(STORAGE.ELRC, String(state.prefs.elrc));
    localStorage.setItem(STORAGE.EMBED, String(state.prefs.embed));
    localStorage.setItem(STORAGE.ASK_ELRC, String(state.prefs.askElrc));
    syncPrefsUI();
  }

  // --------------------------------------------------------------------------
  // Track Selection & Contextual Floating Batch Bar
  // --------------------------------------------------------------------------
  function getTrackKey(track) {
    return `${track.standard_hash || track.hash || ""}_${track.album_audio_id || ""}_${track.songname || ""}_${track.singername || ""}`;
  }

  function getSelectionMap(sourceTag) {
    return sourceTag === "playlist" ? state.selectedPlaylistTracks : state.selectedSearchTracks;
  }

  function getTracksForSource(sourceTag) {
    return sourceTag === "playlist" ? state.playlistTracks : state.searchTracks;
  }

  function syncSelectAllCheckbox(sourceTag) {
    const checkEl = $(sourceTag === "playlist" ? "playlistSelectAllCheck" : "searchSelectAllCheck");
    if (!checkEl) return;
    const tracks = getTracksForSource(sourceTag);
    const selMap = getSelectionMap(sourceTag);
    if (!tracks.length) {
      checkEl.checked = false;
      checkEl.indeterminate = false;
      checkEl.disabled = true;
      return;
    }
    checkEl.disabled = false;
    let checkedInView = 0;
    for (const t of tracks) {
      if (selMap.has(getTrackKey(t))) checkedInView++;
    }
    checkEl.checked = checkedInView === tracks.length;
    checkEl.indeterminate = checkedInView > 0 && checkedInView < tracks.length;
  }

  function syncSelectionUI() {
    syncSelectAllCheckbox("search");
    syncSelectAllCheckbox("playlist");

    const bar = $("batchSelectionBar");
    if (!bar) return;

    const isSelectableTab = state.activeTab === "search" || state.activeTab === "playlist";
    const activeMap = isSelectableTab ? getSelectionMap(state.activeTab) : null;
    const count = activeMap ? activeMap.size : 0;

    bar.classList.toggle("visible", isSelectableTab && count > 0);
    if (count > 0) {
      $("batchSelectionCount").textContent =
        state.activeTab === "search" ? `已勾选 ${count} 首（支持跨页保留）` : `已勾选 ${count} 首`;
      $("batchOpenDownloadModalBtn").textContent = `下载已选 (${count})`;
      $("batchSelectPageBtn").textContent =
        state.activeTab === "search" ? "全选当前页" : "全选本歌单";
    }
  }

  function toggleTrackSelection(sourceTag, idx, checked) {
    const track = getTrackBySource(sourceTag, idx);
    if (!track) return;
    const selMap = getSelectionMap(sourceTag);
    const key = getTrackKey(track);
    if (checked) selMap.set(key, track);
    else selMap.delete(key);

    const container = $(sourceTag === "playlist" ? "playlistTracksBody" : "searchResultsBody");
    const row = container?.querySelector(`.track-row[data-source="${sourceTag}"][data-index="${idx}"]`);
    if (row) row.classList.toggle("checked", checked);
    syncSelectionUI();
  }

  function toggleSelectAllInSource(sourceTag, selectAll) {
    const tracks = getTracksForSource(sourceTag);
    const selMap = getSelectionMap(sourceTag);
    for (const t of tracks) {
      const key = getTrackKey(t);
      if (selectAll) selMap.set(key, t);
      else selMap.delete(key);
    }
    const container = $(sourceTag === "playlist" ? "playlistTracksBody" : "searchResultsBody");
    renderTrackLedger(container, tracks, sourceTag);
  }

  // --------------------------------------------------------------------------
  // Search & Track Ledger Rendering
  // --------------------------------------------------------------------------
  async function performSearch(page = 1) {
    const keyword = $("searchInput").value.trim();
    if (!keyword) {
      showToast("请输入歌名或歌手名称", "info");
      return;
    }
    state.searchKeyword = keyword;
    state.searchPage = page;

    $("searchResultsBody").innerHTML = `
      <div class="empty-state">
        <p class="empty-state-title">正在检索「${escapeHtml(keyword)}」...</p>
        <p class="empty-state-sub">正在连接酷狗曲库</p>
      </div>`;

    try {
      const data = await apiJson(
        `/api/search?keyword=${encodeURIComponent(keyword)}&page=${page}&pagesize=30`
      );
      const list =
        data?.data?.info ||
        data?.data?.lists ||
        data?.data?.list ||
        [];
      state.searchTracks = list.map((item, i) => normalizeTrack(item, (page - 1) * 30 + i + 1));

      renderTrackLedger($("searchResultsBody"), state.searchTracks, "search");
      $("searchPagination").style.display = state.searchTracks.length ? "flex" : "none";
      $("searchPageMeta").textContent = `第 ${page} 页 · 本页 ${state.searchTracks.length} 首`;
      $("prevPageBtn").disabled = page <= 1;
      $("nextPageBtn").disabled = state.searchTracks.length < 30;
    } catch (e) {
      $("searchResultsBody").innerHTML = `
        <div class="empty-state">
          <p class="empty-state-title">检索失败</p>
          <p class="empty-state-sub">${escapeHtml(e.message)}</p>
        </div>`;
    }
  }

  function renderTrackLedger(container, tracks, sourceTag) {
    if (!tracks.length) {
      container.innerHTML = `
        <div class="empty-state">
          <p class="empty-state-title">未找到相关曲目</p>
          <p class="empty-state-sub">尝试更换关键词或检查网络连通性。</p>
        </div>`;
      syncSelectionUI();
      return;
    }

    const selMap = getSelectionMap(sourceTag);

    container.innerHTML = tracks
      .map((t, i) => {
        const isCurrent =
          state.currentTrack &&
          state.currentTrack.standard_hash &&
          state.currentTrack.standard_hash === t.standard_hash;
        const isChecked = selMap.has(getTrackKey(t));
        const tags = [];
        if (t.hash_high) tags.push(`<span class="tag tag-vermilion">HR</span>`);
        if (t.hash_flac) tags.push(`<span class="tag tag-brass">FLAC</span>`);
        if (t.hash_320) tags.push(`<span class="tag">320K</span>`);
        if (!tags.length) tags.push(`<span class="tag">MP3</span>`);

        return `
          <div class="track-row ${isCurrent ? "playing" : ""} ${isChecked ? "checked" : ""}" data-source="${sourceTag}" data-index="${i}">
            <span class="ledger-check-cell">
              <input type="checkbox" class="ledger-check track-select-check" data-source="${sourceTag}" data-index="${i}" ${isChecked ? "checked" : ""} aria-label="勾选 ${escapeHtml(t.songname)}" />
            </span>
            <div class="track-idx">${String(t.idx || i + 1).padStart(2, "0")}</div>
            <div class="track-main">
              <div class="track-name" title="${escapeHtml(t.songname)}">${escapeHtml(t.songname)}</div>
              <div class="track-artist" title="${escapeHtml(t.singername)}">${escapeHtml(t.singername)}</div>
            </div>
            <div class="track-album" title="${escapeHtml(t.album_name)}">${escapeHtml(t.album_name || "—")}</div>
            <div class="track-dur">${formatDuration(t.duration)}</div>
            <div class="track-qualities">${tags.join("")}</div>
            <div class="track-actions">
              <button class="btn btn-xs" data-act="play" data-source="${sourceTag}" data-index="${i}">试听</button>
              <button class="btn btn-xs" data-act="card" data-source="${sourceTag}" data-index="${i}">词卡</button>
              <button class="btn btn-xs btn-ghost" data-act="forge" data-source="${sourceTag}" data-index="${i}">直链</button>
              <button class="btn btn-xs btn-primary" data-act="download" data-source="${sourceTag}" data-index="${i}">下载</button>
            </div>
          </div>`;
      })
      .join("");

    syncSelectionUI();
  }

  function getTrackBySource(source, idx) {
    if (source === "search") return state.searchTracks[idx] || null;
    if (source === "playlist") return state.playlistTracks[idx] || null;
    return null;
  }

  // --------------------------------------------------------------------------
  // Download Flow (Single & Checkbox-First Batch Parameters Modal)
  // --------------------------------------------------------------------------
  function initiateDownload(track) {
    if (!track) return;
    if (state.prefs.askElrc) {
      openDownloadModal([track], null);
    } else {
      executeTrackDownload(track, state.prefs.quality, state.prefs.elrc, state.prefs.embed);
    }
  }

  function openDownloadModal(tracksOrTrack, sourceTag = null) {
    const tracks = Array.isArray(tracksOrTrack)
      ? tracksOrTrack.filter(Boolean)
      : tracksOrTrack
      ? [tracksOrTrack]
      : [];
    if (!tracks.length) return;

    const isBatch = tracks.length > 1 || sourceTag !== null;
    state.pendingDownloadTracks = tracks;
    state.pendingDownloadSource = sourceTag;
    state.pendingModalElrc = state.prefs.elrc;

    if (isBatch) {
      $("downloadModalTitle").textContent = `批量下载参数设置（共 ${tracks.length} 首）`;
      $("dlModalSummarySingle").style.display = "none";
      $("dlModalSummaryBatch").style.display = "flex";
      $("dlModalBatchCount").textContent = `已勾选 ${tracks.length} 首曲目`;
      $("dlModalBatchPreviewList").innerHTML = tracks
        .map(
          (t, idx) =>
            `<div class="dl-batch-preview-item">${String(idx + 1).padStart(2, "0")}. ${escapeHtml(t.singername)} — ${escapeHtml(t.songname)}</div>`
        )
        .join("");
      $("dlModalRememberWrap").style.display = "none";
      $("confirmDownloadModalBtn").textContent = `确认批量下载（${tracks.length} 首）`;
    } else {
      const track = tracks[0];
      $("downloadModalTitle").textContent = "下载参数设置";
      $("dlModalSummarySingle").style.display = "block";
      $("dlModalSummaryBatch").style.display = "none";
      $("dlModalSongName").textContent = track.songname;
      $("dlModalArtistName").textContent = track.singername;
      $("dlModalRememberWrap").style.display = "inline-flex";
      $("confirmDownloadModalBtn").textContent = "确认开始下载";
    }

    fillQualitySelect($("dlModalQualitySelect"), state.prefs.quality);
    updateModalQualityHint();
    $("dlModalEmbedCheck").checked = state.prefs.embed;
    $("dlModalRememberCheck").checked = false;
    updateModalElrcSelection();

    $("downloadModal").classList.add("open");
  }

  function updateModalQualityHint() {
    const hintEl = $("dlModalQualityHint");
    if (!hintEl) return;
    const opt = QUALITY_BY_VALUE[$("dlModalQualitySelect").value];
    hintEl.textContent = opt ? opt.hint : "";
  }

  function updateModalElrcSelection() {
    $("dlChoiceElrc").classList.toggle("selected", state.pendingModalElrc);
    $("dlChoiceLrc").classList.toggle("selected", !state.pendingModalElrc);
  }

  function closeDownloadModal() {
    $("downloadModal").classList.remove("open");
    state.pendingDownloadTracks = [];
    state.pendingDownloadSource = null;
  }

  async function executeTrackDownload(track, quality, useElrc, embedLyrics, opts = {}) {
    const targetHash = pickHashForQuality(track, quality);
    if (!targetHash) {
      if (!opts.silentToast) showToast("该曲目缺少有效 Hash，无法下载", "error");
      return false;
    }

    try {
      const res = await apiPost("/api/download", {
        song_hash: targetHash,
        hash: targetHash,
        standard_hash: track.standard_hash || targetHash,
        album_id: track.album_id || 0,
        album_audio_id: track.album_audio_id || 0,
        quality,
        singername: track.singername,
        songname: track.songname,
        embed_lyrics: embedLyrics,
        embed_split_lyrics: embedLyrics,
        elrc_lyrics: useElrc,
        lyrics_format: useElrc ? "elrc" : "lrc",
      });

      if (res.status === "success" && res.task_id) {
        state.downloadQueue.set(res.task_id, {
          id: res.task_id,
          songname: track.songname,
          singername: track.singername,
          quality,
          elrc_lyrics: useElrc,
          embed_lyrics: embedLyrics,
          status: "pending",
          progress: 5,
          path: "",
          error_msg: "",
        });
        renderDownloadQueue();
        startQueuePolling();
        if (!opts.silentToast) {
          showToast(
            `已加入队列：${track.songname}（${useElrc ? "逐字 eLRC" : "逐句 LRC"}）`,
            "success"
          );
        }
        return true;
      } else {
        if (!opts.silentToast) showToast(res.message || "下载任务创建失败", "error");
        return false;
      }
    } catch (e) {
      if (!opts.silentToast) showToast(`下载请求异常：${e.message}`, "error");
      return false;
    }
  }

  function startQueuePolling() {
    if (state.queuePoller) return;
    state.queuePoller = setInterval(async () => {
      let hasActive = false;
      for (const [taskId, task] of state.downloadQueue.entries()) {
        if (task.status === "success" || task.status === "failed") continue;
        hasActive = true;
        try {
          const st = await apiJson(`/api/download/status?task_id=${encodeURIComponent(taskId)}`);
          if (st.status && st.status !== "not_found") {
            Object.assign(task, st);
            if (st.status === "success") {
              showToast(`下载完成：${task.songname}`, "success");
            } else if (st.status === "failed") {
              showToast(`下载失败：${task.songname}（${st.error_msg || "未知原因"}）`, "error", 4500);
            }
          }
        } catch (_) {}
      }
      renderDownloadQueue();
      if (!hasActive) {
        clearInterval(state.queuePoller);
        state.queuePoller = null;
      }
    }, 1000);
  }

  function renderDownloadQueue() {
    const box = $("downloadQueueBox");
    const list = $("downloadQueueList");
    if (state.downloadQueue.size === 0) {
      box.style.display = "none";
      return;
    }
    box.style.display = "block";
    const items = Array.from(state.downloadQueue.values()).reverse();
    list.innerHTML = items
      .map((t) => {
        const isDone = t.status === "success";
        const isFail = t.status === "failed";
        const pct = isDone ? 100 : isFail ? 0 : Math.max(5, Number(t.progress || 0));
        const fmtTag = t.elrc_lyrics
          ? `<span class="tag tag-vermilion">eLRC 逐字</span>`
          : `<span class="tag">LRC 逐句</span>`;
        const statusText = isDone
          ? t.embed_error
            ? `已完成（内嵌提示：${escapeHtml(t.embed_error)}）`
            : t.embedded_files && t.embedded_files.length
            ? "已完成 · 歌词已内嵌"
            : "已完成"
          : isFail
          ? `失败：${escapeHtml(t.error_msg || "未知错误")}`
          : `下载中 ${pct}%`;

        return `
          <div class="queue-item">
            <div>
              <div class="queue-meta-title">${escapeHtml(t.singername)} — ${escapeHtml(t.songname)}</div>
              <div class="queue-meta-sub">
                <span class="tag tag-brass">${escapeHtml(qualityLabel(t.quality))}</span>
                ${fmtTag}
                <span>${statusText}</span>
              </div>
            </div>
            <div>
              <div class="progress-track">
                <div class="progress-fill ${isDone ? "done" : ""}" style="width:${pct}%"></div>
              </div>
            </div>
            <div>
              ${
                isDone && !t.split_files
                  ? `<button class="btn btn-xs" data-play-task="${escapeHtml(t.id)}">播放本地</button>`
                  : ""
              }
            </div>
          </div>`;
      })
      .join("");
  }

  // --------------------------------------------------------------------------
  // Forge Direct Link Modal
  // --------------------------------------------------------------------------
  function openForgeModal(track) {
    state.forgeTrack = track;
    fillQualitySelect($("forgeQualitySelect"), state.prefs.quality);
    $("forgeDirectUrl").value = "";
    $("forgeGatewayUrl").value = "";
    $("openForgeDirectLink").href = "#";
    $("forgeSongLabel").textContent = `${track.singername} — ${track.songname}`;
    $("forgeModal").classList.add("open");
    forgeAndShow(track, state.prefs.quality);
  }

  async function forgeAndShow(track, quality) {
    const hash = pickHashForQuality(track, quality);
    if (!hash) {
      showToast("该曲目缺少有效 Hash，无法解析直链", "error");
      return;
    }
    showToast(`正在解析 ${qualityLabel(quality)} 直链...`, "info", 1500);

    try {
      const res = await apiPost("/api/forge_link", {
        song_hash: hash,
        hash,
        album_id: track.album_id || 0,
        album_audio_id: track.album_audio_id || 0,
        quality,
        singername: track.singername,
        songname: track.songname,
      });

      if (res.status === "success") {
        $("forgeSongLabel").textContent = `${track.singername} — ${track.songname}［${qualityLabel(quality)}］`;
        $("forgeDirectUrl").value = res.download_url || "未返回直链（可能需要登录或切换音质）";
        $("forgeGatewayUrl").value = res.gateway_url || "";
        $("openForgeDirectLink").href = res.download_url || "#";
        $("forgeQualityHint").textContent = res.download_url
          ? `已按 ${qualityLabel(quality)} 解析，切换音质会重新请求签名直链`
          : `${qualityLabel(quality)} 未返回直链，可尝试切换其他音质`;
      } else {
        showToast(res.message || "直链解析失败", "error");
      }
    } catch (e) {
      showToast(`解析失败：${e.message}`, "error");
    }
  }

  // --------------------------------------------------------------------------
  // Audio Playback (with Adjustable Audition Quality) & Karaoke Lyrics
  // --------------------------------------------------------------------------
  function buildPlayFallbackOrder(preferred) {
    const map = {
      super: ["super", "high", "flac", "320", "128"],
      high: ["high", "flac", "320", "128"],
      flac: ["flac", "320", "128", "high"],
      "320": ["320", "128", "flac"],
      "128": ["128", "320", "flac"],
    };
    const base = map[preferred] || ["320", "128", "flac"];
    return Array.from(new Set(base));
  }

  async function resolveStreamUrlForQuality(track, q) {
    const hash = pickHashForQuality(track, q);
    if (!hash) return "";
    try {
      const res = await apiPost("/api/forge_link", {
        song_hash: hash,
        hash,
        album_id: track.album_id || 0,
        album_audio_id: track.album_audio_id || 0,
        quality: q,
        singername: track.singername,
        songname: track.songname,
      });
      if (res.status === "success" && res.download_url) {
        return res.download_url;
      }
    } catch (_) {}
    return "";
  }

  function updatePlayedQualityBadge(trackInfo) {
    const tag = $("dockPlayedQualityTag");
    if (!tag) return;
    if (!trackInfo) {
      tag.style.display = "none";
      return;
    }
    if (trackInfo.isLocal) {
      tag.textContent = "本地";
      tag.className = "tag tag-jade dock-played-tag";
      tag.style.display = "inline-flex";
      return;
    }
    const q = trackInfo.playedQuality || state.prefs.playQuality || "128";
    tag.textContent = QUALITY_SHORT_TAGS[q] || q.toUpperCase();
    tag.className =
      q === "high" || q === "super"
        ? "tag tag-vermilion dock-played-tag"
        : q === "flac"
        ? "tag tag-brass dock-played-tag"
        : "tag dock-played-tag";
    tag.style.display = "inline-flex";
  }

  async function playOnlineTrack(track, forcedQuality = null) {
    if (!track) return;
    const preferred = forcedQuality || state.prefs.playQuality || "320";
    const tryQualities = buildPlayFallbackOrder(preferred);
    let playUrl = "";
    let usedQuality = preferred;

    showToast(
      `正在加载 ${QUALITY_SHORT_TAGS[preferred] || preferred} 试听：${track.songname}`,
      "info",
      1700
    );

    for (const q of tryQualities) {
      const url = await resolveStreamUrlForQuality(track, q);
      if (url) {
        playUrl = url;
        usedQuality = q;
        break;
      }
    }

    if (!playUrl) {
      showToast("未获取到可试听直链，请检查登录状态或账号 VIP", "error");
      return;
    }

    if (usedQuality !== preferred) {
      showToast(
        `「${track.songname}」暂无 ${QUALITY_SHORT_TAGS[preferred] || preferred} 试听权限，已自动切换为 ${QUALITY_SHORT_TAGS[usedQuality] || usedQuality}`,
        "info",
        3600
      );
    }

    startAudioPlayback({
      ...track,
      playUrl,
      playedQuality: usedQuality,
      isLocal: false,
    });

    // Fetch KRC word-by-word lyrics in background
    fetchLyricsForTrack(track.standard_hash || track.hash, "").then((parsed) => {
      if (state.currentTrack && state.currentTrack.standard_hash === track.standard_hash) {
        applyPlaybackLyrics(parsed);
      }
    });
  }

  async function switchPlaybackQuality(newQuality) {
    state.prefs.playQuality = newQuality;
    savePrefs();

    const cur = state.currentTrack;
    if (!cur || cur.isLocal) {
      showToast(
        `在线试听音质已设为：${QUALITY_LABELS[newQuality] || newQuality}`,
        "success",
        2200
      );
      return;
    }

    if (cur.playedQuality === newQuality) return;
    if (state.switchingQuality) return;
    state.switchingQuality = true;

    const targetLabel = QUALITY_LABELS[newQuality] || newQuality;
    showToast(`正在切换试听音质至 ${targetLabel}...`, "info", 1800);

    try {
      const newUrl = await resolveStreamUrlForQuality(cur, newQuality);
      if (!newUrl) {
        showToast(
          `当前曲目暂不支持 ${targetLabel} 试听（可能需要登录或 VIP），保持当前音质播放`,
          "error",
          3800
        );
        return;
      }

      const audio = $("audioPlayer");
      const resumeTime = Number.isFinite(audio.currentTime) ? audio.currentTime : 0;
      const shouldResume = !audio.paused;

      state.currentTrack.playUrl = newUrl;
      state.currentTrack.playedQuality = newQuality;
      updatePlayedQualityBadge(state.currentTrack);

      const onMetaLoaded = () => {
        audio.removeEventListener("loadedmetadata", onMetaLoaded);
        try {
          if (resumeTime > 0 && Number.isFinite(audio.duration) && resumeTime < audio.duration - 0.5) {
            audio.currentTime = resumeTime;
          }
        } catch (_) {}
        if (shouldResume) {
          audio.play().catch((err) => {
            showToast(`切换音质后恢复播放失败：${err.message}`, "error");
          });
        }
      };
      audio.addEventListener("loadedmetadata", onMetaLoaded);
      audio.src = newUrl;
      audio.load();
      showToast(`已切换为 ${targetLabel} 试听`, "success", 2400);
    } finally {
      state.switchingQuality = false;
    }
  }

  function playLocalAudio(asset) {
    const url = resolveApiUrl(`/api/play_local?path=${encodeURIComponent(asset.audio_path)}`);
    const parts = (asset.name || "").split(" - ");
    const singername = parts.length > 1 ? parts[0].trim() : "本地曲库";
    const songname = parts.length > 1 ? parts.slice(1).join(" - ").trim() : asset.name;

    startAudioPlayback({
      songname,
      singername,
      cover: "",
      playUrl: url,
      isLocal: true,
      lrc_path: asset.lrc_path || "",
      audio_path: asset.audio_path,
    });

    if (asset.lrc_path) {
      fetchLyricsForTrack("", asset.lrc_path).then((parsed) => {
        applyPlaybackLyrics(parsed);
      });
    } else {
      applyPlaybackLyrics({ lines: [], isKrc: false });
    }
  }

  function startAudioPlayback(trackInfo) {
    const audio = $("audioPlayer");
    state.currentTrack = trackInfo;
    audio.src = trackInfo.playUrl;
    audio.play().catch((err) => {
      showToast(`浏览器拦截或播放失败：${err.message}`, "error");
    });

    $("dockTitle").textContent = trackInfo.songname || "未知歌曲";
    $("dockArtist").textContent = trackInfo.singername || "未知歌手";
    $("karaokeSongTitle").textContent = trackInfo.songname || "未知歌曲";
    $("karaokeSongArtist").textContent = trackInfo.singername || "未知歌手";
    $("dockDownloadNowBtn").disabled = Boolean(trackInfo.isLocal);
    updatePlayedQualityBadge(trackInfo);

    const coverSrc = trackInfo.cover
      ? resolveApiUrl(`/api/cover_proxy?url=${encodeURIComponent(trackInfo.cover)}`)
      : "";
    if (coverSrc) {
      $("dockCoverImg").src = coverSrc;
      $("dockCoverImg").style.display = "block";
      $("karaokeCoverImg").src = coverSrc;
      $("karaokeCoverImg").style.display = "block";
    } else {
      $("dockCoverImg").style.display = "none";
      $("karaokeCoverImg").style.display = "none";
    }

    // Highlight current row if visible
    renderTrackLedger($("searchResultsBody"), state.searchTracks, "search");
    if (state.playlistTracks.length) {
      renderTrackLedger($("playlistTracksBody"), state.playlistTracks, "playlist");
    }
  }

  // Parse standard LRC or eLRC (<mm:ss.xx>word) text on client side as fallback
  function parseLrcOrElrcText(text) {
    const lines = [];
    if (!text) return { lines, isKrc: false };
    let hasWordTags = false;
    const lineRe = /^\[(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?\](.*)$/;
    const wordRe = /<(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?>/g;

    const toSec = (m, s, frac) => {
      const ms = frac
        ? frac.length === 2
          ? Number(frac) * 10
          : frac.length === 1
          ? Number(frac) * 100
          : Number(frac)
        : 0;
      return Number(m) * 60 + Number(s) + ms / 1000;
    };

    for (const rawLine of text.split(/\r?\n/)) {
      const trimmed = rawLine.trim();
      const match = lineRe.exec(trimmed);
      if (!match) continue;
      const lineTime = toSec(match[1], match[2], match[3]);
      const rest = match[4] || "";

      const tags = [];
      let m;
      wordRe.lastIndex = 0;
      while ((m = wordRe.exec(rest)) !== null) {
        tags.push({
          idx: m.index,
          endIdx: m.index + m[0].length,
          time: toSec(m[1], m[2], m[3]),
        });
      }

      if (tags.length > 0) {
        hasWordTags = true;
        const words = [];
        let fullText = "";
        for (let i = 0; i < tags.length; i++) {
          const segStart = tags[i].endIdx;
          const segEnd = i + 1 < tags.length ? tags[i + 1].idx : rest.length;
          const seg = rest.slice(segStart, segEnd);
          if (!seg) continue;
          const endTime =
            i + 1 < tags.length ? tags[i + 1].time : tags[i].time + 0.5;
          fullText += seg;
          words.push({
            start: tags[i].time,
            end: Math.max(endTime, tags[i].time + 0.05),
            text: seg,
          });
        }
        if (fullText.trim()) {
          lines.push({ time: lineTime, duration: 0, text: fullText.trim(), words });
        }
      } else {
        const clean = rest.replace(/<[^>]+>/g, "").trim();
        if (clean) {
          lines.push({ time: lineTime, duration: 0, text: clean, words: [] });
        }
      }
    }
    lines.sort((a, b) => a.time - b.time);
    return { lines, isKrc: hasWordTags };
  }

  async function fetchLyricsForTrack(hash, lrcPath) {
    const qs = hash
      ? `hash=${encodeURIComponent(hash)}`
      : `lrc_path=${encodeURIComponent(lrcPath)}`;
    try {
      const res = await apiJson(`/api/lyrics/get?${qs}`);
      if (res.status !== "success") return { lines: [], isKrc: false, rawLrc: "" };
      if (Array.isArray(res.krc_lines) && res.krc_lines.length > 0) {
        return {
          lines: res.krc_lines,
          isKrc: true,
          rawLrc: res.lyrics || "",
          elrc: res.elrc || "",
        };
      }
      const parsed = parseLrcOrElrcText(res.lyrics || "");
      return { ...parsed, rawLrc: res.lyrics || "" };
    } catch (_) {
      return { lines: [], isKrc: false, rawLrc: "" };
    }
  }

  function applyPlaybackLyrics(parsed) {
    state.playbackLyrics = parsed.lines || [];
    state.playbackIsKrc = Boolean(parsed.isKrc);
    state.activeLyricIndex = -1;

    $("karaokeModeTag").textContent = state.playbackIsKrc ? "KRC / eLRC 逐字模式" : "LRC 逐句模式";
    const container = $("karaokeLyricsScroll");

    if (!state.playbackLyrics.length) {
      container.innerHTML = `<div style="color:rgba(244,239,230,0.5); font-family:var(--font-serif); font-size:20px;">暂未找到该曲目的同步歌词</div>`;
      return;
    }

    container.innerHTML = state.playbackLyrics
      .map((line, i) => {
        if (line.words && line.words.length > 0) {
          const spans = line.words
            .map(
              (w, wi) =>
                `<span class="k-word" data-wi="${wi}" style="--fill:0%">${escapeHtml(w.text)}</span>`
            )
            .join("");
          return `<div class="k-line" data-li="${i}">${spans}</div>`;
        }
        return `<div class="k-line plain-sync" data-li="${i}">${escapeHtml(line.text)}</div>`;
      })
      .join("");
  }

  function updateKaraokeFrame() {
    const audio = $("audioPlayer");
    if (!audio || audio.paused) {
      state.karaokeRaf = null;
      return;
    }

    const now = audio.currentTime;
    const lines = state.playbackLyrics;
    if (lines.length > 0) {
      let idx = -1;
      for (let i = 0; i < lines.length; i++) {
        if (now + 0.06 >= lines[i].time) idx = i;
        else break;
      }

      const container = $("karaokeLyricsScroll");
      if (idx !== state.activeLyricIndex) {
        const prevEl = container.querySelector(".k-line.active");
        if (prevEl) {
          prevEl.classList.remove("active");
          prevEl.querySelectorAll(".k-word").forEach((s) => s.style.setProperty("--fill", "0%"));
        }
        state.activeLyricIndex = idx;
        if (idx >= 0) {
          const curEl = container.querySelector(`.k-line[data-li="${idx}"]`);
          if (curEl) {
            curEl.classList.add("active");
            if ($("karaokeDrawer").classList.contains("open")) {
              curEl.scrollIntoView({ behavior: "smooth", block: "center" });
            }
          }
        }
      }

      if (idx >= 0 && lines[idx].words && lines[idx].words.length > 0) {
        const curEl = container.querySelector(`.k-line[data-li="${idx}"]`);
        if (curEl) {
          const wordEls = curEl.querySelectorAll(".k-word");
          const words = lines[idx].words;
          for (let w = 0; w < words.length; w++) {
            const el = wordEls[w];
            if (!el) continue;
            const wd = words[w];
            let pct = 0;
            if (now >= wd.end) pct = 100;
            else if (now > wd.start) {
              const span = Math.max(0.03, wd.end - wd.start);
              pct = Math.min(100, Math.max(0, ((now - wd.start) / span) * 100));
            }
            el.style.setProperty("--fill", `${pct.toFixed(1)}%`);
          }
        }
      }
    }

    state.karaokeRaf = requestAnimationFrame(updateKaraokeFrame);
  }

  // --------------------------------------------------------------------------
  // Playlists
  // --------------------------------------------------------------------------
  async function loadUserPlaylists() {
    const listBox = $("playlistSidebarList");
    listBox.innerHTML = `<div class="empty-state" style="padding:28px 16px;"><p class="empty-state-sub">正在同步云端歌单...</p></div>`;
    try {
      const res = await apiJson("/api/playlist?page=1&pagesize=50");
      const rawList =
        res?.data?.body?.data?.info ||
        res?.data?.info ||
        res?.data?.data?.info ||
        res?.data?.list ||
        res?.info ||
        [];
      state.playlists = Array.isArray(rawList) ? rawList : [];
      $("playlistTotalBadge").textContent = `${state.playlists.length} 个`;

      if (!state.playlists.length) {
        listBox.innerHTML = `<div class="empty-state" style="padding:36px 16px;"><p class="empty-state-sub">暂无歌单，请先前往「账务」扫码登录酷狗账号。</p></div>`;
        return;
      }

      listBox.innerHTML = state.playlists
        .map((pl, idx) => {
          const id = pl.listid ?? pl.global_collection_id ?? pl.id ?? "";
          const name = pl.name || pl.listname || "未命名歌单";
          const count = Number(pl.songcount || pl.count || pl.m_count || pl.song_count || 0);
          let pic = String(pl.pic || pl.img || "")
            .trim()
            .replace(/\{size\}/gi, "200")
            .replace(/^http:/, "https:");
          const thumbHtml = /^https?:\/\//i.test(pic)
            ? `<img class="playlist-thumb" src="${escapeHtml(resolveApiUrl(`/api/cover_proxy?url=${encodeURIComponent(pic)}`))}" alt="" />`
            : `<div class="playlist-thumb" style="display:grid;place-items:center;font-family:var(--font-serif);font-weight:700;color:var(--ink-2);">${escapeHtml(name.charAt(0) || "♪")}</div>`;
          return `
            <button class="playlist-card ${String(id) === String(state.selectedPlaylistId) ? "active" : ""}" data-pl-id="${escapeHtml(id)}" data-pl-idx="${idx}">
              ${thumbHtml}
              <div class="playlist-info">
                <div class="playlist-name">${escapeHtml(name)}</div>
                <div class="playlist-count">${count} 首曲目</div>
              </div>
            </button>`;
        })
        .join("");
    } catch (e) {
      listBox.innerHTML = `<div class="empty-state" style="padding:32px 16px;"><p class="empty-state-sub">获取歌单失败：${escapeHtml(e.message)}</p></div>`;
    }
  }

  async function loadPlaylistTracks(listId) {
    state.selectedPlaylistId = listId;
    state.selectedPlaylistTracks.clear();
    document.querySelectorAll(".playlist-card").forEach((el) => {
      el.classList.toggle("active", el.dataset.plId === String(listId));
    });

    $("playlistTracksBody").innerHTML = `<div class="empty-state"><p class="empty-state-title">正在读取歌单曲目...</p></div>`;
    syncSelectionUI();

    try {
      const res = await apiJson(`/api/playlist/tracks?listid=${encodeURIComponent(listId)}&page=1&pagesize=100`);
      const list =
        res?.data?.body?.data?.info ||
        res?.data?.body?.data ||
        res?.data?.songs ||
        res?.data?.info ||
        res?.data?.list ||
        [];
      state.playlistTracks = (Array.isArray(list) ? list : []).map((item, i) => normalizeTrack(item, i + 1));
      renderTrackLedger($("playlistTracksBody"), state.playlistTracks, "playlist");
    } catch (e) {
      $("playlistTracksBody").innerHTML = `<div class="empty-state"><p class="empty-state-title">读取失败</p><p class="empty-state-sub">${escapeHtml(e.message)}</p></div>`;
      syncSelectionUI();
    }
  }

  // --------------------------------------------------------------------------
  // Local Library
  // --------------------------------------------------------------------------
  async function loadLocalAssets() {
    const grid = $("localAssetsGrid");
    grid.innerHTML = `<div class="empty-state" style="grid-column:1 / -1;"><p class="empty-state-sub">正在扫描本地目录...</p></div>`;
    try {
      const res = await apiJson(`/api/local_lyrics_assets?scope=${encodeURIComponent(state.localScope)}`);
      state.localAssets = res.assets || [];
      renderLocalAssets();
    } catch (e) {
      grid.innerHTML = `<div class="empty-state" style="grid-column:1 / -1;"><p class="empty-state-sub">扫描失败：${escapeHtml(e.message)}</p></div>`;
    }
  }

  function renderLocalAssets() {
    const grid = $("localAssetsGrid");
    const q = $("libraryFilterInput").value.trim().toLowerCase();
    const filtered = state.localAssets.filter((a) => {
      const name = (a.name || a.group || "").toLowerCase();
      return !q || name.includes(q);
    });
    $("libraryCountLabel").textContent = `${filtered.length} 项`;

    if (!filtered.length) {
      grid.innerHTML = `
        <div class="empty-state" style="grid-column:1 / -1;">
          <p class="empty-state-title">暂无匹配的本地曲目</p>
          <p class="empty-state-sub">下载歌曲后将自动出现在此曲库中。</p>
        </div>`;
      return;
    }

    grid.innerHTML = filtered
      .map((a, idx) => {
        const isSplit = a.kind === "split" && Array.isArray(a.audio_paths);
        const title = isSplit ? a.group : a.name;
        const primaryAudio = isSplit ? a.audio_paths[0] || "" : a.audio_path;
        const statusTags = [];
        if (a.format) statusTags.push(`<span class="tag">${escapeHtml(a.format.toUpperCase())}</span>`);
        if (isSplit) statusTags.push(`<span class="tag tag-brass">伴奏分离 (${a.audio_paths.length}轨)</span>`);
        if (a.has_embedded) statusTags.push(`<span class="tag tag-jade">歌词已内嵌</span>`);
        else if (a.has_lrc) statusTags.push(`<span class="tag tag-vermilion">外置 LRC 待内嵌</span>`);
        else statusTags.push(`<span class="tag">无歌词</span>`);

        return `
          <article class="asset-card" data-asset-idx="${idx}">
            <div class="asset-name">${escapeHtml(title)}</div>
            <div class="asset-tags">${statusTags.join("")}</div>
            <div class="asset-actions">
              ${
                primaryAudio
                  ? `<button class="btn btn-xs" data-lib-act="play" data-path="${escapeHtml(primaryAudio)}" data-lrc="${escapeHtml(a.lrc_path || "")}" data-name="${escapeHtml(title)}">试听</button>`
                  : ""
              }
              ${
                a.supported && primaryAudio
                  ? `<button class="btn btn-xs btn-primary" data-lib-act="embed" data-path="${escapeHtml(primaryAudio)}" data-lrc="${escapeHtml(a.lrc_path || "")}" data-name="${escapeHtml(title)}">${a.has_embedded ? "重嵌歌词" : "内嵌歌词"}</button>`
                  : ""
              }
              ${
                a.lrc_path
                  ? `<button class="btn btn-xs" data-lib-act="card" data-lrc="${escapeHtml(a.lrc_path)}" data-name="${escapeHtml(title)}">制词卡</button>`
                  : ""
              }
            </div>
          </article>`;
      })
      .join("");
  }

  // --------------------------------------------------------------------------
  // Account, QR Login & Paths Config
  // --------------------------------------------------------------------------
  async function refreshAccountAndPaths() {
    try {
      const [authRes, cfgRes, pathRes] = await Promise.all([
        apiJson("/api/auth/status"),
        apiJson("/api/config"),
        apiJson("/api/check_paths"),
      ]);

      const auth = authRes.auth || {};
      const loggedIn = Boolean(auth.is_logged_in);
      const vipType = Number(auth.vip_type || 0);
      const uid = auth.userid || 0;

      $("headerStatusDot").className = `status-dot ${loggedIn ? (vipType > 0 ? "vip" : "online") : ""}`;
      $("headerStatusText").textContent = loggedIn
        ? vipType > 0
          ? `VIP · ${uid}`
          : `UID ${uid}`
        : "未登录";

      $("authBadgeTag").textContent = loggedIn ? "已授权" : "未登录";
      $("authBadgeTag").className = `tag ${loggedIn ? "tag-jade" : "tag-vermilion"}`;
      $("authUidVal").textContent = uid && String(uid) !== "0" ? String(uid) : "未登录";
      $("authVipVal").textContent = vipType > 0 ? `VIP Type ${vipType}` : "普通账号 / 概念版";
      $("authDfidVal").textContent = auth.has_dfid
        ? `${auth.dfid} (${auth.has_server_dfid ? "服务端签发" : "已配置"})`
        : "未注册";
      $("authTokenVal").textContent = auth.has_token ? "有效凭证已保存" : "缺失";

      if (pathRes.status === "success") {
        $("normalDirInput").value = pathRes.download_dir || "";
        $("splitDirInput").value = pathRes.split_download_dir || "";
        $("pathsHealthText").textContent =
          pathRes.download_dir_exists && pathRes.split_download_dir_exists
            ? "目录状态正常"
            : "部分目录将在下载时自动创建";
      } else if (cfgRes.config) {
        $("normalDirInput").value = cfgRes.config.download_dir || "";
        $("splitDirInput").value = cfgRes.config.split_download_dir || "";
      }
    } catch (_) {}
  }

  async function startQrLogin() {
    stopQrPolling();
    try {
      const res = await apiPost("/api/login/qr_start");
      if (res.status !== "success" || !res.qrcode_base64) {
        showToast(res.message || "获取登录二维码失败", "error");
        return;
      }
      state.qrKey = res.qrcode_key;
      $("qrCodeImg").src = res.qrcode_base64;
      $("qrStatusText").textContent = "请打开酷狗音乐 App 扫码登录";
      $("qrStageBox").style.display = "flex";

      state.qrPollTimer = setInterval(async () => {
        if (!state.qrKey) return;
        try {
          const chk = await apiPost("/api/login/qr_check", { qrcode_key: state.qrKey });
          const st = Number(chk.login_status);
          if (st === 0) {
            $("qrStatusText").textContent = "二维码已过期，请重新点击发起扫码";
            stopQrPolling();
          } else if (st === 1) {
            $("qrStatusText").textContent = "等待扫描二维码...";
          } else if (st === 2) {
            $("qrStatusText").textContent = "已扫描，请在手机端确认授权...";
          } else if (st === 4) {
            $("qrStatusText").textContent = "登录成功！正在同步账号状态...";
            stopQrPolling();
            showToast("酷狗扫码登录成功", "success");
            setTimeout(() => {
              $("qrStageBox").style.display = "none";
              refreshAccountAndPaths();
            }, 900);
          }
        } catch (_) {}
      }, 2200);
    } catch (e) {
      showToast(`发起扫码异常：${e.message}`, "error");
    }
  }

  function stopQrPolling() {
    if (state.qrPollTimer) {
      clearInterval(state.qrPollTimer);
      state.qrPollTimer = null;
    }
    state.qrKey = null;
  }

  // ==========================================================================
  // ENHANCED ARTISTIC LYRIC CARD STUDIO (形式美法则 Canvas 渲染引擎)
  // ==========================================================================

  const STUDIO_RATIOS = {
    "3:4": [1200, 1600],
    "1:1": [1200, 1200],
    "4:5": [1200, 1500],
    "9:16": [1080, 1920],
    "16:9": [1600, 900],
  };

  const STUDIO_PALETTES = {
    ivory: {
      bg: "#F5EFE4",
      bgAlt: "#EAE1D1",
      ink: "#1E1A17",
      sub: "#6C6258",
      accent: "#B83A2A",
      rule: "rgba(30, 26, 23, 0.16)",
      isDark: false,
    },
    obsidian: {
      bg: "#161413",
      bgAlt: "#26211D",
      ink: "#F4EDE2",
      sub: "#A69B8E",
      accent: "#D4A359",
      rule: "rgba(244, 237, 226, 0.16)",
      isDark: true,
    },
    prussian: {
      bg: "#132232",
      bgAlt: "#1D354D",
      ink: "#F2EFE9",
      sub: "#9AB0C4",
      accent: "#D99559",
      rule: "rgba(242, 239, 233, 0.17)",
      isDark: true,
    },
    celadon: {
      bg: "#E5ECE6",
      bgAlt: "#D4DFD6",
      ink: "#1E2B24",
      sub: "#5B6E63",
      accent: "#A64438",
      rule: "rgba(30, 43, 36, 0.16)",
      isDark: false,
    },
    terracotta: {
      bg: "#341F1B",
      bgAlt: "#4C2E27",
      ink: "#F8F0E5",
      sub: "#C7ADA0",
      accent: "#E3B26F",
      rule: "rgba(248, 240, 229, 0.18)",
      isDark: true,
    },
  };

  const TEMPLATE_NAMES = {
    letterpress: "宣纸诗笺",
    vinyl: "黑胶封套",
    vertical: "东方竖排",
    chromatic: "色域胶片",
    swiss: "瑞士网格",
    gallery: "美术馆展签",
  };

  // Load track into Lyric Card Studio (does NOT affect audio playback!)
  async function openSongInStudio(track) {
    if (!track) return;
    switchTab("studio");

    state.studio.title = track.songname || "未知曲目";
    state.studio.artist = track.singername || "未知歌手";
    state.studio.note = track.album_name || "";
    $("studioTitleInput").value = state.studio.title;
    $("studioArtistInput").value = state.studio.artist;
    $("studioNoteInput").value = state.studio.note;

    if (track.cover) {
      loadStudioCover(resolveApiUrl(`/api/cover_proxy?url=${encodeURIComponent(track.cover)}`));
    } else {
      state.studio.coverImg = null;
      state.studio.coverUrl = "";
      renderLyricCard();
    }

    $("studioLyricPicker").innerHTML = `<div style="padding:18px; text-align:center; color:var(--ink-2); font-size:12.5px;">正在加载歌词...</div>`;
    const parsed = await fetchLyricsForTrack(
      track.standard_hash || track.hash || "",
      track.lrc_path || ""
    );

    state.studio.sourceLines = (parsed.lines || []).filter((l) => l.text && l.text.trim());
    state.studio.selectedIndices = new Set();
    state.studio.heroIndex = -1;

    if (state.studio.sourceLines.length > 0) {
      // Pick 4 representative lines from near chorus / middle (or beginning if short)
      const start = Math.min(
        Math.max(0, Math.floor(state.studio.sourceLines.length * 0.25)),
        Math.max(0, state.studio.sourceLines.length - 4)
      );
      for (let i = start; i < Math.min(start + 4, state.studio.sourceLines.length); i++) {
        state.studio.selectedIndices.add(i);
      }
      syncSelectedLinesToTextarea();
    }
    renderStudioLyricPicker();
    renderLyricCard();
  }

  function renderStudioLyricPicker() {
    const box = $("studioLyricPicker");
    if (!state.studio.sourceLines.length) {
      box.innerHTML = `<div style="padding:18px; text-align:center; color:var(--ink-2); font-size:12.5px;">暂无在线歌词，可直接在下方文本框输入或粘贴任意歌词。</div>`;
      return;
    }

    const sortedSelected = Array.from(state.studio.selectedIndices).sort((a, b) => a - b);

    box.innerHTML = state.studio.sourceLines
      .map((line, i) => {
        const isSel = state.studio.selectedIndices.has(i);
        const orderPos = sortedSelected.indexOf(i);
        const isHero = isSel && orderPos === state.studio.heroIndex;
        return `
          <div class="lyric-pick-row ${isHero ? "hero" : isSel ? "selected" : ""}" data-pick-idx="${i}">
            <span style="flex:1; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">${escapeHtml(line.text)}</span>
            ${
              isSel
                ? `<button type="button" class="lyric-pick-hero-btn" data-hero-pos="${orderPos}" title="设为视觉焦句">${isHero ? "焦句 ★" : "设焦句"}</button>`
                : ""
            }
          </div>`;
      })
      .join("");
  }

  function syncSelectedLinesToTextarea() {
    const sorted = Array.from(state.studio.selectedIndices).sort((a, b) => a - b);
    const lines = sorted.map((i) => state.studio.sourceLines[i].text);
    state.studio.customLines = lines.length ? lines : [" "];
    $("studioCustomLyrics").value = lines.join("\n");
    $("studioLineCountLabel").textContent = `${lines.length} 行`;
  }

  function loadStudioCover(url) {
    state.studio.coverUrl = url;
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => {
      state.studio.coverImg = img;
      extractCoverPalette(img);
      renderLyricCard();
    };
    img.onerror = () => {
      state.studio.coverImg = null;
      renderLyricCard();
    };
    img.src = url;
  }

  // Extract harmonic deep/accent colors from cover image via offscreen canvas
  function extractCoverPalette(img) {
    try {
      const c = document.createElement("canvas");
      const size = 36;
      c.width = size;
      c.height = size;
      const ctx = c.getContext("2d");
      ctx.drawImage(img, 0, 0, size, size);
      const data = ctx.getImageData(0, 0, size, size).data;

      let rSum = 0, gSum = 0, bSum = 0, count = 0;
      let bestSat = -1, accR = 184, accG = 58, accB = 42;

      for (let i = 0; i < data.length; i += 4) {
        const r = data[i], g = data[i + 1], b = data[i + 2];
        const max = Math.max(r, g, b), min = Math.min(r, g, b);
        const luma = 0.299 * r + 0.587 * g + 0.114 * b;
        rSum += r; gSum += g; bSum += b; count++;

        const sat = max === 0 ? 0 : (max - min) / max;
        if (sat > bestSat && luma > 45 && luma < 225) {
          bestSat = sat;
          accR = r; accG = g; accB = b;
        }
      }

      const avgR = Math.round(rSum / count);
      const avgG = Math.round(gSum / count);
      const avgB = Math.round(bSum / count);

      // Build rich dark archival tone & vibrant warm accent
      const darkR = Math.round(avgR * 0.24 + 14);
      const darkG = Math.round(avgG * 0.24 + 12);
      const darkB = Math.round(avgB * 0.24 + 12);
      const midR = Math.round(avgR * 0.45 + 20);
      const midG = Math.round(avgG * 0.45 + 18);
      const midB = Math.round(avgB * 0.45 + 18);

      const bgHex = `rgb(${darkR}, ${darkG}, ${darkB})`;
      const bgAltHex = `rgb(${midR}, ${midG}, ${midB})`;
      const accHex = `rgb(${accR}, ${accG}, ${accB})`;

      state.studio.extractedColors = {
        bg: bgHex,
        bgAlt: bgAltHex,
        accent: accHex,
        soft: `rgba(${Math.min(255, accR + 60)}, ${Math.min(255, accG + 60)}, ${Math.min(255, accB + 60)}, 0.35)`,
        ink: "#F8F3EA",
        sub: "rgba(248, 243, 234, 0.72)",
        rule: "rgba(248, 243, 234, 0.20)",
        isDark: true,
      };
      $("autoCoverSwatchDot").style.background = `linear-gradient(135deg, ${bgHex}, ${accHex})`;
    } catch (_) {}
  }

  function resolveStudioPalette() {
    const s = state.studio;
    if (s.palette !== "auto") {
      return STUDIO_PALETTES[s.palette] || STUDIO_PALETTES.ivory;
    }
    // Auto palette adapts gracefully to each template's natural paper/sleeve mood
    if (s.template === "letterpress" || s.template === "vertical" || s.template === "gallery") {
      return {
        ...STUDIO_PALETTES.ivory,
        accent: s.coverImg ? s.extractedColors.accent : "#B83A2A",
      };
    }
    if (s.template === "swiss") {
      return {
        ...STUDIO_PALETTES.ivory,
        bg: "#F4EFE6",
        accent: s.coverImg ? s.extractedColors.accent : "#B83A2A",
      };
    }
    // Vinyl & Chromatic default to rich extracted cover dark palette
    return s.coverImg ? s.extractedColors : STUDIO_PALETTES.obsidian;
  }

  function getGrainPatternCanvas() {
    if (cachedGrainCanvas) return cachedGrainCanvas;
    const c = document.createElement("canvas");
    c.width = 160;
    c.height = 160;
    const ctx = c.getContext("2d");
    const imgData = ctx.createImageData(160, 160);
    const d = imgData.data;
    // Deterministic PRNG for clean repeatable paper fiber grain
    let seed = 4219;
    for (let i = 0; i < d.length; i += 4) {
      seed = (seed * 16807) % 2147483647;
      const v = (seed & 255);
      d[i] = v;
      d[i + 1] = v;
      d[i + 2] = v;
      d[i + 3] = 28;
    }
    ctx.putImageData(imgData, 0, 0);
    cachedGrainCanvas = c;
    return c;
  }

  function applyGrainTexture(ctx, w, h, intensityPct) {
    if (intensityPct <= 0) return;
    ctx.save();
    ctx.globalAlpha = (intensityPct / 100) * 0.42;
    const pat = ctx.createPattern(getGrainPatternCanvas(), "repeat");
    ctx.fillStyle = pat;
    ctx.fillRect(0, 0, w, h);
    ctx.restore();
  }

  // Draw cover artwork cleanly with cover-fit cropping (square, vinyl, arch)
  function drawCoverArt(ctx, img, x, y, size, style, pal) {
    if (style === "none") return;
    ctx.save();

    // Soft gallery drop shadow
    ctx.shadowColor = "rgba(0, 0, 0, 0.24)";
    ctx.shadowBlur = size * 0.14;
    ctx.shadowOffsetY = size * 0.05;

    if (style === "vinyl") {
      // Spun vinyl disc with label
      const cx = x + size / 2;
      const cy = y + size / 2;
      const r = size / 2;

      ctx.beginPath();
      ctx.arc(cx, cy, r, 0, Math.PI * 2);
      ctx.fillStyle = "#141211";
      ctx.fill();
      ctx.shadowColor = "transparent";

      // Micro-grooves
      for (let gr = r * 0.42; gr < r * 0.94; gr += 4.5) {
        ctx.beginPath();
        ctx.arc(cx, cy, gr, 0, Math.PI * 2);
        ctx.strokeStyle = gr % 9 < 4.5 ? "rgba(255,255,255,0.06)" : "rgba(0,0,0,0.35)";
        ctx.lineWidth = 1;
        ctx.stroke();
      }

      // Specular sheen wedge
      const sheen = ctx.createLinearGradient(x, y, x + size, y + size);
      sheen.addColorStop(0, "rgba(255,255,255,0)");
      sheen.addColorStop(0.45, "rgba(255,255,255,0.11)");
      sheen.addColorStop(0.55, "rgba(255,255,255,0.02)");
      sheen.addColorStop(1, "rgba(255,255,255,0)");
      ctx.beginPath();
      ctx.arc(cx, cy, r * 0.96, 0, Math.PI * 2);
      ctx.fillStyle = sheen;
      ctx.fill();

      // Center art label
      const labelR = r * 0.40;
      ctx.save();
      ctx.beginPath();
      ctx.arc(cx, cy, labelR, 0, Math.PI * 2);
      ctx.clip();
      if (img) {
        drawCoverImageCropped(ctx, img, cx - labelR, cy - labelR, labelR * 2, labelR * 2);
      } else {
        ctx.fillStyle = pal.accent;
        ctx.fillRect(cx - labelR, cy - labelR, labelR * 2, labelR * 2);
      }
      ctx.restore();

      // Spindle hole
      ctx.beginPath();
      ctx.arc(cx, cy, r * 0.055, 0, Math.PI * 2);
      ctx.fillStyle = pal.bg;
      ctx.fill();
      ctx.restore();
      return;
    }

    // Clip path for square or arch
    ctx.beginPath();
    if (style === "arch") {
      const r = size / 2;
      ctx.moveTo(x, y + size);
      ctx.lineTo(x, y + r);
      ctx.arc(x + r, y + r, r, Math.PI, 0, false);
      ctx.lineTo(x + size, y + size);
      ctx.closePath();
    } else {
      ctx.rect(x, y, size, size);
    }
    ctx.fillStyle = pal.bgAlt;
    ctx.fill();
    ctx.shadowColor = "transparent";
    ctx.clip();

    if (img) {
      drawCoverImageCropped(ctx, img, x, y, size, size);
    } else {
      // Minimalist geometric archival fallback plate (no empty grey box!)
      const grad = ctx.createLinearGradient(x, y, x + size, y + size);
      grad.addColorStop(0, pal.accent);
      grad.addColorStop(1, pal.bgAlt);
      ctx.fillStyle = grad;
      ctx.fillRect(x, y, size, size);
      ctx.strokeStyle = "rgba(255,255,255,0.22)";
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.arc(x + size * 0.5, y + size * 0.5, size * 0.28, 0, Math.PI * 2);
      ctx.stroke();
      ctx.beginPath();
      ctx.arc(x + size * 0.5, y + size * 0.5, size * 0.12, 0, Math.PI * 2);
      ctx.stroke();
    }

    ctx.restore();

    // Subtle crisp border
    ctx.save();
    ctx.strokeStyle = pal.rule;
    ctx.lineWidth = 1.5;
    if (style === "arch") {
      const r = size / 2;
      ctx.beginPath();
      ctx.moveTo(x, y + size);
      ctx.lineTo(x, y + r);
      ctx.arc(x + r, y + r, r, Math.PI, 0, false);
      ctx.lineTo(x + size, y + size);
      ctx.closePath();
      ctx.stroke();
    } else {
      ctx.strokeRect(x, y, size, size);
    }
    ctx.restore();
  }

  function drawCoverImageCropped(ctx, img, x, y, w, h) {
    const iw = img.naturalWidth || img.width;
    const ih = img.naturalHeight || img.height;
    const scale = Math.max(w / iw, h / ih);
    const sw = w / scale;
    const sh = h / scale;
    const sx = (iw - sw) / 2;
    const sy = (ih - sh) / 2;
    ctx.drawImage(img, sx, sy, sw, sh, x, y, w, h);
  }

  // Carved Chinese Vermilion Seal Stamp (朱砂印章)
  function drawVermilionSeal(ctx, x, y, size, text, color) {
    const chars = Array.from((text || "乐笺").trim()).slice(0, 4);
    if (!chars.length) return;
    ctx.save();
    const sealColor = color || "#B83A2A";
    ctx.fillStyle = sealColor;
    ctx.strokeStyle = sealColor;

    // Outer slightly softened square stamp
    const r = Math.max(4, size * 0.08);
    ctx.beginPath();
    ctx.roundRect(x, y, size, size, r);
    ctx.fill();

    // Inner white carved border
    ctx.strokeStyle = "rgba(252, 248, 240, 0.85)";
    ctx.lineWidth = Math.max(1.5, size * 0.045);
    const inset = size * 0.11;
    ctx.strokeRect(x + inset, y + inset, size - inset * 2, size - inset * 2);

    ctx.fillStyle = "#FCF8F0";
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    const fontFamily = `"Noto Serif SC", "Songti SC", "STSong", Georgia, serif`;

    if (chars.length === 1) {
      ctx.font = `700 ${Math.round(size * 0.54)}px ${fontFamily}`;
      ctx.fillText(chars[0], x + size / 2, y + size / 2 + 1);
    } else if (chars.length === 2) {
      ctx.font = `700 ${Math.round(size * 0.36)}px ${fontFamily}`;
      ctx.fillText(chars[0], x + size / 2, y + size * 0.33);
      ctx.fillText(chars[1], x + size / 2, y + size * 0.69);
    } else {
      // 3 or 4 chars: traditional 2x2 right-to-left seal grid
      ctx.font = `700 ${Math.round(size * 0.31)}px ${fontFamily}`;
      const pos = [
        [0.67, 0.33],
        [0.67, 0.68],
        [0.33, 0.33],
        [0.33, 0.68],
      ];
      chars.forEach((ch, idx) => {
        ctx.fillText(ch, x + size * pos[idx][0], y + size * pos[idx][1]);
      });
    }
    ctx.restore();
  }

  // Acoustic Rhythm Bar derived deterministically from lyric syllables (节奏与韵律)
  function drawAcousticWave(ctx, x, y, width, height, lines, color) {
    ctx.save();
    const seedStr = lines.join("") || "KwDownload";
    const barCount = Math.max(24, Math.min(56, Math.floor(width / 10)));
    const step = width / barCount;
    ctx.fillStyle = color;

    for (let i = 0; i < barCount; i++) {
      const chCode = seedStr.charCodeAt(i % seedStr.length) || 65;
      const wave =
        0.25 +
        0.75 *
          Math.abs(
            Math.sin((i * 0.42) + (chCode % 13) * 0.35) *
              Math.cos(i * 0.14 + 0.6)
          );
      const bh = Math.max(3, height * wave);
      ctx.globalAlpha = 0.25 + wave * 0.55;
      ctx.fillRect(x + i * step, y + (height - bh) / 2, Math.max(2, step * 0.42), bh);
    }
    ctx.restore();
  }

  // Smart CJK + Latin wrapping for horizontal lyrics
  function wrapTextLines(ctx, rawLines, maxWidth) {
    const out = [];
    rawLines.forEach((raw, rawIdx) => {
      const text = raw.trim();
      if (!text) return;
      let cur = "";
      for (const ch of Array.from(text)) {
        const test = cur + ch;
        if (ctx.measureText(test).width > maxWidth && cur.length > 0) {
          out.push({ text: cur, sourceLineIdx: rawIdx });
          cur = ch;
        } else {
          cur = test;
        }
      }
      if (cur) out.push({ text: cur, sourceLineIdx: rawIdx });
    });
    return out;
  }

  function formatTodayEditorial() {
    const d = new Date();
    return `${d.getFullYear()}.${String(d.getMonth() + 1).padStart(2, "0")}.${String(d.getDate()).padStart(2, "0")}`;
  }

  function drawAiBackgroundLayer(ctx, W, H, pal, x = 0, y = 0, w = W, h = H) {
    const s = state.studio;
    if (!s.aiBgImg) return;
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, y, w, h);
    ctx.clip();
    drawCoverImageCropped(ctx, s.aiBgImg, x, y, w, h);
    const veilAlpha = Math.max(0.1, Math.min(0.92, (Number(s.aiBgDim) || 58) / 100));
    ctx.globalAlpha = veilAlpha;
    ctx.fillStyle = pal.bg || (pal.isDark ? "#161413" : "#F5EFE4");
    ctx.fillRect(x, y, w, h);
    ctx.restore();
  }

  function renderLyricCard(targetCanvas = null, scaleMultiplier = 1) {
    const s = state.studio;
    const [baseW, baseH] = STUDIO_RATIOS[s.ratio] || STUDIO_RATIOS["3:4"];
    const canvas = targetCanvas || $("lyricCardCanvas");
    const W = Math.round(baseW * scaleMultiplier);
    const H = Math.round(baseH * scaleMultiplier);

    if (canvas.width !== W || canvas.height !== H) {
      canvas.width = W;
      canvas.height = H;
    }

    if (!targetCanvas && s.stageMode === "canvas") {
      $("studioCanvasDimTag").textContent = `${baseW} × ${baseH} px`;
      $("studioTemplateTag").textContent = TEMPLATE_NAMES[s.template] || s.template;
      $("studioColorHint").textContent = s.aiBgImg
        ? "AI 意境底图 + 矢量高清排版"
        : "实时矢量级 Canvas 渲染";
    }

    const ctx = canvas.getContext("2d");
    ctx.save();
    ctx.scale(scaleMultiplier, scaleMultiplier);

    const pal = resolveStudioPalette();
    const lines = s.customLines.filter((l) => l.trim().length > 0);
    const safeLines = lines.length ? lines : ["留白之处，自有余韵"];
    const margin = Math.round(Math.min(baseW, baseH) * (s.marginPct / 100));
    const fontFamily =
      s.font === "serif"
        ? `"Noto Serif SC", "Songti SC", "STSong", Georgia, serif`
        : `"HarmonyOS Sans SC", "PingFang SC", system-ui, sans-serif`;
    const monoFamily = `"JetBrains Mono", ui-monospace, monospace`;

    // Dispatch to one of the 6 Formal-Beauty Templates
    if (s.template === "vertical") {
      drawTemplateVertical(ctx, baseW, baseH, margin, pal, safeLines, fontFamily, monoFamily);
    } else if (s.template === "vinyl") {
      drawTemplateVinyl(ctx, baseW, baseH, margin, pal, safeLines, fontFamily, monoFamily);
    } else if (s.template === "chromatic") {
      drawTemplateChromatic(ctx, baseW, baseH, margin, pal, safeLines, fontFamily, monoFamily);
    } else if (s.template === "swiss") {
      drawTemplateSwiss(ctx, baseW, baseH, margin, pal, safeLines, fontFamily, monoFamily);
    } else if (s.template === "gallery") {
      drawTemplateGallery(ctx, baseW, baseH, margin, pal, safeLines, fontFamily, monoFamily);
    } else {
      drawTemplateLetterpress(ctx, baseW, baseH, margin, pal, safeLines, fontFamily, monoFamily);
    }

    // Tactile paper / film grain overlay
    applyGrainTexture(ctx, baseW, baseH, s.grain);

    ctx.restore();
  }

  // --- Template 1: 宣纸诗笺 (Archival Letterpress) ---
  function drawTemplateLetterpress(ctx, W, H, M, pal, lines, fontFamily, monoFamily) {
    const s = state.studio;
    // Soft warm paper gradient
    const bgGrad = ctx.createLinearGradient(0, 0, W, H);
    bgGrad.addColorStop(0, pal.bg);
    bgGrad.addColorStop(1, pal.bgAlt);
    ctx.fillStyle = bgGrad;
    ctx.fillRect(0, 0, W, H);
    drawAiBackgroundLayer(ctx, W, H, pal);

    // Double museum hairline border
    const frameInset = Math.round(M * 0.48);
    ctx.strokeStyle = pal.rule;
    ctx.lineWidth = 1.5;
    ctx.strokeRect(frameInset, frameInset, W - frameInset * 2, H - frameInset * 2);
    ctx.strokeStyle = pal.rule;
    ctx.lineWidth = 0.75;
    ctx.strokeRect(frameInset + 10, frameInset + 10, W - (frameInset + 10) * 2, H - (frameInset + 10) * 2);

    // Top editorial header bar
    const topY = M + 8;
    ctx.fillStyle = pal.sub;
    ctx.font = `500 20px ${monoFamily}`;
    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillText("ARCHIVAL LYRIC EDITION · 乐笺", M, topY);

    if (s.showDate) {
      ctx.textAlign = "right";
      ctx.fillText(formatTodayEditorial(), W - M, topY);
    }

    // Hairline under header
    ctx.strokeStyle = pal.rule;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(M, topY + 38);
    ctx.lineTo(W - M, topY + 38);
    ctx.stroke();

    const isWide = W > H * 1.15;
    const coverSize =
      s.coverStyle === "none"
        ? 0
        : isWide
        ? Math.min(340, Math.round(H * 0.44))
        : Math.min(280, Math.round(Math.min(W, H) * 0.25));

    let textX = M;
    let textW = W - M * 2;
    let textTop = topY + 76;

    if (coverSize > 0) {
      if (isWide) {
        drawCoverArt(ctx, s.coverImg, M, Math.round((H - coverSize) / 2) + 8, coverSize, s.coverStyle, pal);
        textX = M + coverSize + 64;
        textW = W - textX - M;
      } else {
        const cx =
          s.align === "center"
            ? Math.round((W - coverSize) / 2)
            : s.align === "golden"
            ? Math.round(M + (W - M * 2 - coverSize) * 0.382)
            : M;
        drawCoverArt(ctx, s.coverImg, cx, textTop, coverSize, s.coverStyle, pal);
        textTop += coverSize + 58;
      }
    }

    // Optional oversized refined quotation mark
    if (s.showQuoteMark) {
      ctx.save();
      ctx.fillStyle = pal.accent;
      ctx.globalAlpha = 0.24;
      ctx.font = `700 112px Georgia, serif`;
      ctx.textAlign = s.align === "center" ? "center" : "left";
      ctx.textBaseline = "top";
      const qx = s.align === "center" ? textX + textW / 2 : textX - 6;
      ctx.fillText("“", qx, textTop - 44);
      ctx.restore();
    }

    // Draw Lyric Block with contrast & golden vertical rhythm
    const footerH = 148;
    const availH = H - M - footerH - textTop;
    drawHorizontalLyricBlock(ctx, lines, textX, textTop, textW, availH, pal, fontFamily);

    // Bottom Colophon
    const footY = H - M - 94;
    ctx.strokeStyle = pal.rule;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(M, footY - 22);
    ctx.lineTo(W - M, footY - 22);
    ctx.stroke();

    if (s.showWave) {
      drawAcousticWave(ctx, M, footY - 12, Math.min(240, W * 0.24), 20, lines, pal.accent);
    }

    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillStyle = pal.ink;
    ctx.font = `700 32px ${fontFamily}`;
    ctx.fillText(`《${s.title || "无题"}》`, M, footY + (s.showWave ? 18 : 6));

    ctx.fillStyle = pal.sub;
    ctx.font = `400 23px ${fontFamily}`;
    const subLine = s.note ? `${s.artist} · ${s.note}` : s.artist;
    ctx.fillText(subLine, M, footY + (s.showWave ? 62 : 50));

    if (s.showSeal) {
      const sealSize = 72;
      drawVermilionSeal(ctx, W - M - sealSize, footY + 6, sealSize, s.sealText, pal.accent);
    }
  }

  // --- Template 2: 黑胶封套 (Vinyl Sleeve) ---
  function drawTemplateVinyl(ctx, W, H, M, pal, lines, fontFamily, monoFamily) {
    const s = state.studio;
    const darkPal = pal.isDark ? pal : STUDIO_PALETTES.obsidian;

    const grad = ctx.createRadialGradient(W * 0.3, H * 0.25, 40, W * 0.5, H * 0.5, Math.max(W, H));
    grad.addColorStop(0, darkPal.bgAlt);
    grad.addColorStop(1, darkPal.bg);
    ctx.fillStyle = grad;
    ctx.fillRect(0, 0, W, H);
    drawAiBackgroundLayer(ctx, W, H, darkPal);

    // Subtle sleeve inner border
    ctx.strokeStyle = "rgba(255,255,255,0.09)";
    ctx.lineWidth = 1.5;
    ctx.strokeRect(M * 0.5, M * 0.5, W - M, H - M);

    const isWide = W > H * 1.15;
    const jacketSize = isWide
      ? Math.min(340, Math.round(H * 0.48))
      : Math.min(340, Math.round(Math.min(W, H) * 0.30));

    // Vinyl disc peeking out from behind album sleeve
    const sleeveX = isWide ? M : Math.round((W - jacketSize * 1.32) / 2);
    const sleeveY = isWide ? Math.round((H - jacketSize) / 2) - 10 : M + 36;

    if (s.coverStyle !== "none") {
      // Disc peeking to the right
      drawCoverArt(
        ctx,
        s.coverImg,
        sleeveX + Math.round(jacketSize * 0.36),
        sleeveY + 6,
        jacketSize - 12,
        "vinyl",
        darkPal
      );
      // Album jacket in front
      drawCoverArt(ctx, s.coverImg, sleeveX, sleeveY, jacketSize, "square", darkPal);
    }

    // Catalog metadata top right
    ctx.fillStyle = darkPal.sub;
    ctx.font = `500 18px ${monoFamily}`;
    ctx.textAlign = "right";
    ctx.textBaseline = "top";
    ctx.fillText(`33⅓ RPM · STEREO · ${s.showDate ? formatTodayEditorial() : "HI-FI"}`, W - M, M * 0.72);

    const textX = isWide ? sleeveX + Math.round(jacketSize * 1.46) + 28 : M;
    const textW = W - textX - M;
    const textTop = isWide ? M + 48 : sleeveY + jacketSize + 64;
    const availH = H - M - 132 - textTop;

    drawHorizontalLyricBlock(ctx, lines, textX, textTop, textW, availH, darkPal, fontFamily);

    // Bottom vinyl label bar
    const footY = H - M - 84;
    ctx.strokeStyle = "rgba(255,255,255,0.14)";
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(M, footY - 18);
    ctx.lineTo(W - M, footY - 18);
    ctx.stroke();

    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillStyle = darkPal.ink;
    ctx.font = `700 32px ${fontFamily}`;
    ctx.fillText(s.title || "无题", M, footY);

    ctx.fillStyle = darkPal.accent;
    ctx.font = `500 22px ${fontFamily}`;
    ctx.fillText(s.note ? `${s.artist}  /  ${s.note}` : s.artist, M, footY + 44);

    if (s.showWave) {
      drawAcousticWave(ctx, W - M - 220, footY + 18, 220, 34, lines, darkPal.accent);
    }
  }

  // --- Template 3: 东方竖排 (Traditional East Asian Vertical Scroll · 乌丝栏) ---
  function drawTemplateVertical(ctx, W, H, M, pal, lines, fontFamily, monoFamily) {
    const s = state.studio;
    const bgGrad = ctx.createLinearGradient(0, 0, 0, H);
    bgGrad.addColorStop(0, pal.bg);
    bgGrad.addColorStop(1, pal.bgAlt);
    ctx.fillStyle = bgGrad;
    ctx.fillRect(0, 0, W, H);
    drawAiBackgroundLayer(ctx, W, H, pal);

    // Traditional book-page border (四周双边)
    const outerM = Math.round(M * 0.52);
    ctx.strokeStyle = pal.rule;
    ctx.lineWidth = 2.5;
    ctx.strokeRect(outerM, outerM, W - outerM * 2, H - outerM * 2);
    ctx.lineWidth = 1;
    ctx.strokeRect(outerM + 8, outerM + 8, W - (outerM + 8) * 2, H - (outerM + 8) * 2);

    // Golden-ratio Sky Margin (天头) > Earth Margin (地脚)
    const skyTop = Math.round(H * 0.145);
    const earthBottom = Math.round(H * 0.875);
    const colAreaH = earthBottom - skyTop;

    // Right-to-left vertical columns
    const fontSize = Math.min(Math.max(34, s.fontSize), 66);
    const charStep = Math.round(fontSize * 1.24);
    const maxCharsPerCol = Math.max(4, Math.floor(colAreaH / charStep));

    // Split long lines into vertical columns
    const columns = [];
    lines.forEach((raw, srcIdx) => {
      const chars = Array.from(raw.trim());
      for (let i = 0; i < chars.length; i += maxCharsPerCol) {
        columns.push({
          chars: chars.slice(i, i + maxCharsPerCol),
          srcIdx,
        });
      }
    });

    const colGap = Math.round(fontSize * Math.max(1.45, s.lineHeight * 0.95));
    const rightStart = W - M - fontSize * 0.7;
    const leftReserve = M + 150;
    const availW = Math.max(200, rightStart - leftReserve);
    const effectiveGap =
      columns.length > 1 ? Math.min(colGap, Math.floor(availW / columns.length)) : colGap;

    // Draw subtle vertical 乌丝栏 column rules
    if (s.showQuoteMark) {
      ctx.strokeStyle = pal.rule;
      ctx.lineWidth = 0.8;
      for (let i = 0; i <= columns.length; i++) {
        const rx = rightStart + effectiveGap * 0.5 - i * effectiveGap;
        if (rx < leftReserve - 20) break;
        ctx.beginPath();
        ctx.moveTo(rx, skyTop - 16);
        ctx.lineTo(rx, earthBottom + 16);
        ctx.stroke();
      }
    }

    // Render vertical characters right-to-left
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    columns.forEach((col, ci) => {
      const cx = rightStart - ci * effectiveGap;
      if (cx < leftReserve) return;
      const isHero = col.srcIdx === s.heroIndex;
      ctx.fillStyle = isHero ? pal.accent : pal.ink;
      ctx.font = `${isHero ? 700 : 500} ${fontSize}px ${fontFamily}`;

      col.chars.forEach((ch, ri) => {
        const cy = skyTop + ri * charStep + fontSize * 0.5;
        if (/[—–\-~…《》「」『』（）()]/.test(ch)) {
          ctx.save();
          ctx.translate(cx, cy);
          ctx.rotate(Math.PI / 2);
          ctx.fillText(ch, 0, 0);
          ctx.restore();
        } else {
          ctx.fillText(ch, cx, cy);
        }
      });
    });

    // Left vertical colophon (落款) + Seal + Optional Cover Medallion
    const sigX = M + 46;
    if (s.coverStyle !== "none") {
      const thumbSize = Math.min(136, Math.round(W * 0.12));
      drawCoverArt(ctx, s.coverImg, M + 8, skyTop - 6, thumbSize, s.coverStyle, pal);
    }

    const titleChars = Array.from(`「${s.title || "无题"}」`);
    const artistChars = Array.from(s.artist || "");
    const sigFont = 26;
    ctx.font = `700 ${sigFont}px ${fontFamily}`;
    ctx.fillStyle = pal.ink;

    const sigStartY = s.coverStyle !== "none" ? skyTop + 178 : skyTop + 20;
    titleChars.forEach((ch, idx) => {
      const y = sigStartY + idx * (sigFont * 1.18);
      if (y < earthBottom - 100) ctx.fillText(ch, sigX + 24, y);
    });

    ctx.font = `400 22px ${fontFamily}`;
    ctx.fillStyle = pal.sub;
    artistChars.forEach((ch, idx) => {
      const y = sigStartY + 26 + idx * 27;
      if (y < earthBottom - 100) ctx.fillText(ch, sigX - 14, y);
    });

    if (s.showSeal) {
      drawVermilionSeal(ctx, sigX - 18, earthBottom - 76, 62, s.sealText, pal.accent);
    }

    if (s.showDate) {
      ctx.font = `400 17px ${monoFamily}`;
      ctx.fillStyle = pal.sub;
      ctx.textAlign = "right";
      ctx.fillText(formatTodayEditorial(), W - M, H - outerM - 34);
    }
  }

  // --- Template 4: 色域胶片 (Chromatic Film · Cover Ambient Aura) ---
  function drawTemplateChromatic(ctx, W, H, M, pal, lines, fontFamily, monoFamily) {
    const s = state.studio;
    const ext = s.coverImg ? s.extractedColors : pal;

    // Deep cinematic base
    ctx.fillStyle = ext.bg || "#1A1817";
    ctx.fillRect(0, 0, W, H);

    // Organic multi-orb ambient wash (like blurred film halation)
    const drawOrb = (cx, cy, r, color, alpha) => {
      ctx.save();
      ctx.globalAlpha = alpha;
      const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, r);
      g.addColorStop(0, color);
      g.addColorStop(1, "transparent");
      ctx.fillStyle = g;
      ctx.fillRect(0, 0, W, H);
      ctx.restore();
    };
    drawOrb(W * 0.22, H * 0.24, Math.max(W, H) * 0.65, ext.accent || "#B83A2A", 0.55);
    drawOrb(W * 0.82, H * 0.72, Math.max(W, H) * 0.68, ext.bgAlt || "#4A3228", 0.75);

    // Soft blurred cover atmosphere if cover is present (or crisp AI art background)
    if (s.aiBgImg) {
      drawAiBackgroundLayer(ctx, W, H, { bg: "#141110", isDark: true });
    } else if (s.coverImg) {
      ctx.save();
      ctx.globalAlpha = 0.22;
      ctx.filter = "blur(64px)";
      drawCoverImageCropped(ctx, s.coverImg, -80, -80, W + 160, H + 160);
      ctx.restore();
    }

    // Subtle dark scrim for guaranteed WCAG AAA typography contrast
    const scrim = ctx.createLinearGradient(0, 0, 0, H);
    scrim.addColorStop(0, "rgba(12, 10, 10, 0.28)");
    scrim.addColorStop(0.5, "rgba(12, 10, 10, 0.42)");
    scrim.addColorStop(1, "rgba(12, 10, 10, 0.72)");
    ctx.fillStyle = scrim;
    ctx.fillRect(0, 0, W, H);

    // 35mm film rebate ticks top & bottom
    if (s.showQuoteMark) {
      ctx.fillStyle = "rgba(255, 248, 236, 0.22)";
      const count = Math.floor(W / 76);
      for (let i = 0; i < count; i++) {
        const tx = 28 + i * 76;
        ctx.fillRect(tx, 18, 26, 12);
        ctx.fillRect(tx, H - 30, 26, 12);
      }
    }

    const filmPal = {
      bg: "#161413",
      bgAlt: "#26211D",
      ink: "#FAF5EC",
      sub: "rgba(250, 245, 236, 0.70)",
      accent: ext.accent || "#E5B672",
      rule: "rgba(250, 245, 236, 0.20)",
      isDark: true,
    };

    const topY = M + 18;
    ctx.fillStyle = filmPal.sub;
    ctx.font = `500 18px ${monoFamily}`;
    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillText("ISO 400 · CHROMATIC EDITION", M, topY);
    if (s.showDate) {
      ctx.textAlign = "right";
      ctx.fillText(`FRAME 24A · ${formatTodayEditorial()}`, W - M, topY);
    }

    const isWide = W > H * 1.15;
    const coverSize =
      s.coverStyle === "none"
        ? 0
        : isWide
        ? Math.min(320, Math.round(H * 0.46))
        : Math.min(340, Math.round(Math.min(W, H) * 0.30));

    let textX = M;
    let textW = W - M * 2;
    let textTop = topY + 60;

    if (coverSize > 0) {
      if (isWide) {
        drawCoverArt(ctx, s.coverImg, M, Math.round((H - coverSize) / 2), coverSize, s.coverStyle, filmPal);
        textX = M + coverSize + 60;
        textW = W - textX - M;
      } else {
        const cx = s.align === "center" ? Math.round((W - coverSize) / 2) : M;
        drawCoverArt(ctx, s.coverImg, cx, textTop, coverSize, s.coverStyle, filmPal);
        textTop += coverSize + 56;
      }
    }

    const availH = H - M - 130 - textTop;
    drawHorizontalLyricBlock(ctx, lines, textX, textTop, textW, availH, filmPal, fontFamily);

    // Bottom Cinema Subtitle Footer
    const footY = H - M - 86;
    ctx.strokeStyle = filmPal.rule;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(M, footY - 18);
    ctx.lineTo(W - M, footY - 18);
    ctx.stroke();

    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillStyle = filmPal.ink;
    ctx.font = `700 32px ${fontFamily}`;
    ctx.fillText(s.title || "无题", M, footY);
    ctx.fillStyle = filmPal.sub;
    ctx.font = `400 22px ${fontFamily}`;
    ctx.fillText(s.note ? `${s.artist} · ${s.note}` : s.artist, M, footY + 42);

    if (s.showWave) {
      drawAcousticWave(ctx, W - M - 210, footY + 14, 210, 34, lines, "#FAF5EC");
    }
  }

  // --- Template 5: 瑞士网格 (Swiss Bauhaus Asymmetric Grid) ---
  function drawTemplateSwiss(ctx, W, H, M, pal, lines, fontFamily, monoFamily) {
    const s = state.studio;
    ctx.fillStyle = pal.bg;
    ctx.fillRect(0, 0, W, H);
    drawAiBackgroundLayer(ctx, W, H, pal);

    // Bold Swiss color block along top golden proportion (38.2% accent stripe)
    const headerBandH = Math.round(H * 0.14);
    ctx.fillStyle = pal.accent;
    ctx.fillRect(0, 0, W, headerBandH);

    // High-contrast Swiss typography inside top band
    ctx.fillStyle = "#FCF9F2";
    ctx.textBaseline = "middle";
    ctx.textAlign = "left";
    ctx.font = `700 40px ${fontFamily}`;
    ctx.fillText(s.title || "无题", M, headerBandH * 0.44);

    ctx.font = `500 21px ${monoFamily}`;
    ctx.globalAlpha = 0.88;
    ctx.fillText((s.artist || "UNKNOWN").toUpperCase(), M, headerBandH * 0.76);
    ctx.globalAlpha = 1;

    if (s.showDate) {
      ctx.textAlign = "right";
      ctx.font = `600 20px ${monoFamily}`;
      ctx.fillText(formatTodayEditorial(), W - M, headerBandH * 0.52);
    }

    // Asymmetric Vertical Grid Divider (Golden section 0.382 / 0.618)
    const splitX = Math.round(W * 0.36);
    const bodyTop = headerBandH + 46;
    const bodyBottom = H - M;

    ctx.strokeStyle = pal.rule;
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.moveTo(splitX, headerBandH);
    ctx.lineTo(splitX, H);
    ctx.stroke();

    // Left column: Cover plate + Swiss technical index
    const leftW = splitX - M - 28;
    if (s.coverStyle !== "none" && leftW > 120) {
      const cSize = Math.min(leftW, 300);
      drawCoverArt(ctx, s.coverImg, M, bodyTop, cSize, s.coverStyle, pal);
    }

    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillStyle = pal.sub;
    ctx.font = `600 16px ${monoFamily}`;
    const metaY = bodyBottom - 130;
    ctx.fillText("FORMAT / HI-RES ARCHIVE", M, metaY);
    ctx.fillText(`LINES  / ${String(lines.length).padStart(2, "0")}`, M, metaY + 26);
    if (s.note) {
      ctx.fillStyle = pal.ink;
      ctx.font = `500 20px ${fontFamily}`;
      ctx.fillText(s.note, M, metaY + 62);
    }

    if (s.showSeal) {
      drawVermilionSeal(ctx, M, metaY - 82, 58, s.sealText, pal.accent);
    }

    // Right column: Main Lyric Composition
    const textX = splitX + 42;
    const textW = W - textX - M;
    const availH = bodyBottom - bodyTop - (s.showWave ? 64 : 16);
    drawHorizontalLyricBlock(ctx, lines, textX, bodyTop, textW, availH, pal, fontFamily);

    if (s.showWave) {
      drawAcousticWave(ctx, textX, bodyBottom - 36, textW, 28, lines, pal.accent);
    }
  }

  // --- Template 6: 美术馆展签 (Gallery Exhibition Placard) ---
  function drawTemplateGallery(ctx, W, H, M, pal, lines, fontFamily, monoFamily) {
    const s = state.studio;
    // Matte gallery wall background
    ctx.fillStyle = pal.bgAlt;
    ctx.fillRect(0, 0, W, H);

    // Recessed ivory museum mat card
    const matM = Math.round(M * 0.65);
    ctx.save();
    ctx.shadowColor = "rgba(28, 25, 23, 0.14)";
    ctx.shadowBlur = 44;
    ctx.shadowOffsetY = 16;
    ctx.fillStyle = pal.bg;
    ctx.fillRect(matM, matM, W - matM * 2, H - matM * 2);
    ctx.restore();
    drawAiBackgroundLayer(ctx, W, H, pal, matM, matM, W - matM * 2, H - matM * 2);

    const innerM = matM + Math.round(M * 0.72);
    const isWide = W > H * 1.15;
    const coverSize =
      s.coverStyle === "none"
        ? 0
        : isWide
        ? Math.min(340, Math.round(H * 0.50))
        : Math.min(420, Math.round(Math.min(W, H) * 0.36));

    let textX = innerM;
    let textW = W - innerM * 2;
    let textTop = innerM + 10;

    if (coverSize > 0) {
      if (isWide) {
        drawCoverArt(ctx, s.coverImg, innerM, Math.round((H - coverSize) / 2), coverSize, s.coverStyle, pal);
        textX = innerM + coverSize + 56;
        textW = W - textX - innerM;
      } else {
        const cx = Math.round((W - coverSize) / 2);
        drawCoverArt(ctx, s.coverImg, cx, textTop, coverSize, s.coverStyle, pal);
        textTop += coverSize + 54;
      }
    }

    const footH = 140;
    const availH = H - innerM - footH - textTop;
    drawHorizontalLyricBlock(ctx, lines, textX, textTop, textW, availH, pal, fontFamily);

    // Exhibition Placard Footer
    const footY = H - innerM - 92;
    if (s.showWave) {
      drawAcousticWave(ctx, innerM, footY - 34, W - innerM * 2, 22, lines, pal.accent);
    }

    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillStyle = pal.sub;
    ctx.font = `500 16px ${monoFamily}`;
    ctx.fillText("EXHIBITION ARCHIVE · SOUND OBJECT", innerM, footY + 4);

    ctx.fillStyle = pal.ink;
    ctx.font = `700 30px ${fontFamily}`;
    ctx.fillText(s.title || "无题", innerM, footY + 30);

    ctx.fillStyle = pal.sub;
    ctx.font = `400 21px ${fontFamily}`;
    ctx.fillText(s.note ? `${s.artist} — ${s.note}` : s.artist, innerM, footY + 68);

    if (s.showSeal) {
      drawVermilionSeal(ctx, W - innerM - 64, footY + 24, 64, s.sealText, pal.accent);
    }
  }

  // Shared horizontal typographic engine with auto-fit scaling & Hero Line Contrast
  function drawHorizontalLyricBlock(ctx, rawLines, x, y, maxW, maxH, pal, fontFamily) {
    const s = state.studio;
    let fontSize = s.fontSize;
    let wrapped = [];
    let lineStep = 0;

    // Auto-scale down gracefully if text exceeds available vertical space
    for (let attempt = 0; attempt < 10; attempt++) {
      ctx.font = `600 ${fontSize}px ${fontFamily}`;
      wrapped = wrapTextLines(ctx, rawLines, maxW);
      lineStep = Math.round(fontSize * s.lineHeight);
      if (wrapped.length * lineStep <= Math.max(120, maxH) || fontSize <= 24) break;
      fontSize = Math.max(24, Math.round(fontSize * 0.90));
    }

    const totalH = wrapped.length * lineStep;
    const startY = y + Math.max(0, Math.round((maxH - totalH) * 0.42));

    ctx.textBaseline = "top";
    wrapped.forEach((item, idx) => {
      const isHero = item.sourceLineIdx === s.heroIndex;
      const drawFontSize = isHero ? Math.round(fontSize * 1.1) : fontSize;
      ctx.font = `${isHero ? 700 : 600} ${drawFontSize}px ${fontFamily}`;

      let drawX = x;
      if (s.align === "center") {
        ctx.textAlign = "center";
        drawX = x + maxW / 2;
      } else if (s.align === "golden") {
        ctx.textAlign = "left";
        drawX = x + Math.round((idx % 2 === 1 ? 0.08 : 0) * maxW);
      } else {
        ctx.textAlign = "left";
      }

      const ly = startY + idx * lineStep;
      ctx.fillStyle = isHero ? pal.accent : pal.ink;
      ctx.fillText(item.text, drawX, ly);

      // Subtle architectural underline accent for hero line
      if (isHero) {
        const tw = ctx.measureText(item.text).width;
        const ux = s.align === "center" ? drawX - tw / 2 : drawX;
        ctx.save();
        ctx.fillStyle = pal.accent;
        ctx.globalAlpha = 0.25;
        ctx.fillRect(ux, ly + drawFontSize + 6, tw, 4);
        ctx.restore();
      }
    });
  }

  // ==========================================================================
  // AI IMAGE GENERATION LYRIC CARD ENGINE (Pure Frontend API Connector)
  // ==========================================================================

  const AI_PRESETS = {
    openai: {
      protocol: "openai_images",
      baseUrl: "https://api.openai.com/v1",
      model: "gpt-image-1",
    },
    siliconflow: {
      protocol: "openai_images",
      baseUrl: "https://api.siliconflow.cn/v1",
      model: "Qwen/Qwen-Image",
    },
    ark: {
      protocol: "openai_images",
      baseUrl: "https://ark.cn-beijing.volces.com/api/v3",
      model: "doubao-seedream-3-0-t2i-250415",
    },
    gemini: {
      protocol: "gemini_native",
      baseUrl: "https://generativelanguage.googleapis.com",
      model: "gemini-2.5-flash-image",
    },
    openrouter: {
      protocol: "openai_chat",
      baseUrl: "https://openrouter.ai/api/v1",
      model: "google/gemini-2.5-flash-image-preview",
    },
  };

  const AI_STYLE_PROMPTS = {
    ink_wash:
      "Traditional East Asian ink-wash painting (水墨留白) on warm handmade Xuan cotton paper, distant misty mountains, subtle gold-leaf flecks, poetic negative space, vermilion seal accent, refined museum print aesthetic",
    film_photo:
      "35mm analog cinema photography, subtle Kodak Portra / Cinestill halation and fine film grain, moody nostalgic lighting inspired by Wong Kar-wai and Shunji Iwai, shallow depth of field, atmospheric bokeh",
    oil_impasto:
      "Impressionist oil painting texture, rich luminous brushwork inspired by Monet and Turner, soft golden twilight glow, tactile canvas weave, poetic color harmony",
    anime_shinkai:
      "Japanese lyrical anime illustration in the spirit of Makoto Shinkai, translucent sunlit clouds, shimmering water reflections, emotional pastel twilight palette, crisp delicate detailing",
    minimal_editorial:
      "Minimalist Swiss editorial poster art, refined architectural geometry, tactile matte archival paper grain, understated warm neutral palette with one bold vermilion accent",
    cyber_dream:
      "Dreamy midnight vinyl listening room atmosphere, rainy neon reflections on glass, deep obsidian and amber cinematic palette, subtle analog glow, moody modern album artwork",
  };

  const TEMPLATE_STYLE_PROMPTS = {
    letterpress:
      "Archival East Asian letterpress poetry card on warm cream cotton rag paper, fine hairline borders, delicate botanical ink wash shadow, museum editorial typography, small carved vermilion red seal stamp",
    vinyl:
      "Audiophile dark vinyl record sleeve poster, deep matte charcoal texture, warm brass accents, subtle vinyl record groove sheen, moody nocturnal lighting, high-end indie album typography",
    vertical:
      "Classical Chinese vertical scroll poetry poster (东方竖排宣纸词笺), warm aged Xuan paper texture, faint vertical ruling lines (乌丝栏), generous sky margin whitespace, refined Song-style serif calligraphy, vermilion seal",
    chromatic:
      "35mm chromatic analog film poster, dreamy blurred color-field aura glow, subtle film grain and frame rebate marks, atmospheric dark vignette, poetic cinema subtitle aesthetic",
    swiss:
      "Swiss Bauhaus asymmetric editorial poster, structured golden-ratio grid, warm off-white matte stock, bold geometric color accent band, clean modernist typography",
    gallery:
      "Contemporary art gallery exhibition placard, recessed ivory museum mat board with soft natural gallery shadow, serene minimalist fine-art composition, understated archival typography",
  };

  function persistAiConfig() {
    try {
      localStorage.setItem(STORAGE.AI_CONFIG, JSON.stringify(state.studio.aiConfig));
    } catch (_) {}
    syncAiConfigUI();
  }

  function syncAiConfigUI() {
    const cfg = state.studio.aiConfig;
    if ($("aiProtocolSelect")) $("aiProtocolSelect").value = cfg.protocol || "openai_images";
    if ($("aiBaseUrlInput")) $("aiBaseUrlInput").value = cfg.baseUrl || "";
    if ($("aiApiKeyInput")) $("aiApiKeyInput").value = cfg.apiKey || "";
    if ($("aiModelInput")) $("aiModelInput").value = cfg.model || "";
    if ($("aiSizeSelect")) $("aiSizeSelect").value = cfg.size || "auto";
    if ($("aiStyleSelect")) $("aiStyleSelect").value = cfg.style || "auto";
    if ($("aiUseCoverRefCheck")) $("aiUseCoverRefCheck").checked = Boolean(cfg.useCoverRef);

    $("aiGenModeGroup")
      ?.querySelectorAll("[data-ai-mode]")
      .forEach((b) => b.classList.toggle("active", b.dataset.aiMode === (cfg.genMode || "full_card")));

    const isReady = Boolean(cfg.baseUrl?.trim() && cfg.apiKey?.trim() && cfg.model?.trim());
    const tag = $("aiConfigStatusTag");
    if (tag) {
      if (isReady) {
        tag.textContent = `已就绪 · ${cfg.model.trim().slice(0, 22)}`;
        tag.className = "tag tag-jade";
      } else {
        tag.textContent = "未配置 API";
        tag.className = "tag";
      }
    }
    if ($("aiConfigSummaryHint")) {
      $("aiConfigSummaryHint").textContent = isReady
        ? `${cfg.protocol} · 点击修改`
        : "首次使用请填写 API 地址与密钥";
    }
    if ($("studioAiBgMaskRow")) {
      $("studioAiBgMaskRow").style.display = state.studio.aiBgImg ? "flex" : "none";
    }
    if ($("studioAiBgDimRange")) $("studioAiBgDimRange").value = String(state.studio.aiBgDim);
    if ($("studioAiBgDimVal")) $("studioAiBgDimVal").textContent = `${state.studio.aiBgDim}%`;
  }

  function setAiStatusBanner(message = "", type = "info") {
    const box = $("aiStatusBanner");
    if (!box) return;
    if (!message) {
      box.style.display = "none";
      box.textContent = "";
      return;
    }
    box.className = `ai-status-banner ${type}`;
    box.textContent = message;
    box.style.display = "block";
  }

  function getActiveAiItem() {
    const s = state.studio;
    if (!s.aiHistory.length) return null;
    return s.aiHistory.find((item) => item.id === s.aiActiveId) || s.aiHistory[0];
  }

  function setStudioStageMode(mode) {
    const s = state.studio;
    s.stageMode = mode === "ai" ? "ai" : "canvas";

    $("studioStageModeGroup")
      ?.querySelectorAll("[data-stage-mode]")
      .forEach((b) => b.classList.toggle("active", b.dataset.stageMode === s.stageMode));

    const activeAi = getActiveAiItem();
    const isAi = s.stageMode === "ai";

    if ($("lyricCardCanvas")) $("lyricCardCanvas").style.display = isAi ? "none" : "block";
    if ($("studioAiStageWrap")) $("studioAiStageWrap").style.display = isAi ? "flex" : "none";
    if ($("studioExportScaleWrap")) $("studioExportScaleWrap").style.display = isAi ? "none" : "flex";
    if ($("studioAiReadyDot")) $("studioAiReadyDot").style.display = activeAi ? "inline-block" : "none";

    if (isAi) {
      const imgEl = $("studioAiPreviewImg");
      const emptyEl = $("studioAiEmptyHint");
      const quickEl = $("studioAiQuickActions");
      if (activeAi) {
        imgEl.src = activeAi.dataUrl || activeAi.url;
        imgEl.style.display = "block";
        emptyEl.style.display = "none";
        if (quickEl) quickEl.style.display = "flex";
        $("studioCanvasDimTag").textContent = activeAi.ratio || s.ratio;
        $("studioTemplateTag").textContent = activeAi.mode === "art_bg" ? "AI 意境底图" : "AI 整卡海报";
        $("studioColorHint").textContent = `模型：${activeAi.model || "AI Image"}`;
      } else {
        imgEl.style.display = "none";
        emptyEl.style.display = s.aiGenerating ? "none" : "block";
        if (quickEl) quickEl.style.display = "none";
        $("studioCanvasDimTag").textContent = s.ratio;
        $("studioTemplateTag").textContent = "AI 生图待命";
        $("studioColorHint").textContent = "在右侧配置生图模型 API 即可创作";
      }
    } else {
      if ($("studioAiQuickActions")) $("studioAiQuickActions").style.display = "none";
      renderLyricCard();
    }
  }

  function renderAiHistoryStrip() {
    const strip = $("studioAiHistoryStrip");
    if (!strip) return;
    const list = state.studio.aiHistory;
    if (!list.length) {
      strip.style.display = "none";
      strip.innerHTML = "";
      return;
    }
    strip.style.display = "flex";
    strip.innerHTML = list
      .map((item) => {
        const isActive = item.id === state.studio.aiActiveId;
        const badge = item.mode === "art_bg" ? "底图" : "整卡";
        return `
          <button type="button" class="ai-hist-item ${isActive ? "active" : ""}" data-ai-hist-id="${escapeHtml(item.id)}" title="${escapeHtml(item.model || "AI 作品")} (${badge})">
            <img src="${escapeHtml(item.dataUrl || item.url)}" alt="AI 词笺历史" />
            <span class="ai-hist-badge">${badge}</span>
          </button>`;
      })
      .join("");
  }

  function buildAiLyricPrompt() {
    const s = state.studio;
    const cfg = s.aiConfig;
    const lines = s.customLines.map((l) => l.trim()).filter(Boolean);
    const safeLines = lines.length ? lines : ["山河远阔，人间烟火", "无一是你，无一不是你"];
    const lyricBlock = safeLines.join("\n");
    const styleDesc =
      cfg.style && cfg.style !== "auto" && AI_STYLE_PROMPTS[cfg.style]
        ? AI_STYLE_PROMPTS[cfg.style]
        : TEMPLATE_STYLE_PROMPTS[s.template] || TEMPLATE_STYLE_PROMPTS.letterpress;

    const ratioHint = {
      "3:4": "vertical 3:4 art poster layout",
      "1:1": "balanced 1:1 square album card layout",
      "4:5": "vertical 4:5 editorial magazine card layout",
      "9:16": "tall 9:16 mobile wallpaper poster layout",
      "16:9": "cinematic 16:9 widescreen frame layout",
    }[s.ratio] || "vertical 3:4 art poster layout";

    const title = (s.title || "无题").trim();
    const artist = (s.artist || "").trim();
    const note = (s.note || "").trim();
    const seal = (s.sealText || "乐笺").trim();

    if (cfg.genMode === "art_bg") {
      return [
        `Create a museum-quality poetic illustration background inspired by the song "${title}"${artist ? ` by ${artist}` : ""} and these lyrics:`,
        lyricBlock,
        `Visual direction: ${styleDesc}.`,
        `Composition: ${ratioHint}, generous calm breathing whitespace in the center/upper area suitable for overlaying fine lyric typography later, balanced light and atmosphere, high aesthetic restraint.`,
        `STRICT REQUIREMENT: Pure visual artwork ONLY. Absolutely NO text, NO Chinese characters, NO English letters, NO numbers, NO watermarks, NO logos, NO signatures.`,
      ].join("\n\n");
    }

    const colophon = [
      `Song title: 《${title}》`,
      artist ? `Artist: ${artist}` : "",
      note ? `Subtitle: ${note}` : "",
      s.showSeal && seal ? `Small subtle red vermilion seal stamp: ${seal}` : "",
    ]
      .filter(Boolean)
      .join(" | ");

    return [
      `Design an exquisite, museum-grade artistic lyric card poster (${ratioHint}).`,
      `Visual aesthetic: ${styleDesc}.`,
      `Render the following exact lyrics prominently with crisp, accurate, legible typography, elegant spacing, and harmonious negative space (do not misspell, alter, or duplicate any characters):`,
      `"""\n${lyricBlock}\n"""`,
      `Bottom metadata colophon (smaller refined typography): ${colophon}.`,
      `Requirements: follow golden-ratio visual balance, high contrast between text and backdrop for effortless readability, refined archival print craft, no messy artifacts or gibberish characters.`,
    ].join("\n\n");
  }

  function resolveOpenAiImageSize(ratio, model, sizePref) {
    if (sizePref === "omit") return null;
    if (sizePref && sizePref !== "auto") return sizePref;

    const m = String(model || "").toLowerCase();
    const isWide = ratio === "16:9";
    const isSquare = ratio === "1:1";

    if (m.includes("dall-e-3")) {
      if (isSquare) return "1024x1024";
      return isWide ? "1792x1024" : "1024x1792";
    }
    if (m.includes("gpt-image")) {
      if (isSquare) return "1024x1024";
      return isWide ? "1536x1024" : "1024x1536";
    }
    if (m.includes("flux") || m.includes("qwen") || m.includes("kolors") || m.includes("sd")) {
      if (isSquare) return "1024x1024";
      if (ratio === "9:16") return "720x1280";
      if (isWide) return "1280x720";
      return "768x1024";
    }
    if (isSquare) return "1024x1024";
    return isWide ? "1536x1024" : "1024x1536";
  }

  function getStudioCoverDataUrl(maxDim = 512) {
    const img = state.studio.coverImg;
    if (!img) return null;
    try {
      const iw = img.naturalWidth || img.width;
      const ih = img.naturalHeight || img.height;
      if (!iw || !ih) return null;
      const scale = Math.min(1, maxDim / Math.max(iw, ih));
      const c = document.createElement("canvas");
      c.width = Math.max(1, Math.round(iw * scale));
      c.height = Math.max(1, Math.round(ih * scale));
      c.getContext("2d").drawImage(img, 0, 0, c.width, c.height);
      return c.toDataURL("image/jpeg", 0.86);
    } catch (_) {
      return null;
    }
  }

  function normalizeOpenAiEndpoint(baseUrl, suffix) {
    const clean = String(baseUrl || "").trim().replace(/\/+$/, "");
    if (!clean) return "";
    if (clean.endsWith(suffix)) return clean;
    if (suffix === "/images/generations" && /\/images\/(generations|edits)$/.test(clean)) return clean;
    if (suffix === "/chat/completions" && /\/chat\/completions$/.test(clean)) return clean;
    if (/\/v\d+[a-z0-9-]*$/i.test(clean)) return `${clean}${suffix}`;
    return `${clean}/v1${suffix}`;
  }

  function extractImageFromTextContent(text) {
    const str = String(text || "");
    const dataUriMatch = str.match(/data:image\/[a-zA-Z0-9.+-]+;base64,[A-Za-z0-9+/=\s]+/);
    if (dataUriMatch) {
      return { dataUrl: dataUriMatch[0].replace(/\s+/g, "") };
    }
    const mdImgMatch = str.match(/!\[[^\]]*\]\((https?:\/\/[^\s)]+)\)/i);
    if (mdImgMatch) {
      return { url: mdImgMatch[1] };
    }
    const bareUrlMatch = str.match(/https?:\/\/[^\s"'<>)]+\.(?:png|jpe?g|webp|gif)(?:\?[^\s"'<>)]*)?/i);
    if (bareUrlMatch) {
      return { url: bareUrlMatch[0] };
    }
    return null;
  }

  function extractImageFromGenericJson(data) {
    if (!data || typeof data !== "object") return null;

    // 1. OpenAI Images / SiliconFlow / Volcengine Ark / ModelScope style
    const arrays = [data.data, data.images, data.output?.results, data.result?.images];
    for (const arr of arrays) {
      if (Array.isArray(arr) && arr.length > 0) {
        const first = arr[0];
        if (typeof first === "string") {
          if (first.startsWith("data:image/")) return { dataUrl: first };
          if (/^https?:\/\//i.test(first)) return { url: first };
          if (first.length > 200) return { dataUrl: `data:image/png;base64,${first}` };
        }
        if (first && typeof first === "object") {
          if (first.b64_json) return { dataUrl: `data:image/png;base64,${first.b64_json}` };
          if (first.base64) return { dataUrl: `data:image/png;base64,${first.base64}` };
          if (first.url) {
            return first.url.startsWith("data:image/") ? { dataUrl: first.url } : { url: first.url };
          }
          if (first.image_url?.url) {
            const u = first.image_url.url;
            return u.startsWith("data:image/") ? { dataUrl: u } : { url: u };
          }
        }
      }
    }

    // 2. Gemini native generateContent & Imagen predict
    const parts = data.candidates?.[0]?.content?.parts;
    if (Array.isArray(parts)) {
      for (const p of parts) {
        const inline = p?.inlineData || p?.inline_data;
        if (inline?.data) {
          const mime = inline.mimeType || inline.mime_type || "image/png";
          return { dataUrl: `data:${mime};base64,${inline.data}` };
        }
      }
    }
    if (Array.isArray(data.predictions) && data.predictions[0]?.bytesBase64Encoded) {
      const mime = data.predictions[0].mimeType || "image/png";
      return { dataUrl: `data:${mime};base64,${data.predictions[0].bytesBase64Encoded}` };
    }

    // 3. OpenAI Chat Completions multimodal / OpenRouter image output
    const msg = data.choices?.[0]?.message;
    if (msg) {
      if (Array.isArray(msg.images)) {
        for (const im of msg.images) {
          const u = im?.image_url?.url || im?.url || (typeof im === "string" ? im : "");
          if (u) return u.startsWith("data:image/") ? { dataUrl: u } : { url: u };
          if (im?.b64_json) return { dataUrl: `data:image/png;base64,${im.b64_json}` };
        }
      }
      if (Array.isArray(msg.content)) {
        for (const part of msg.content) {
          if (part?.image_url?.url) {
            const u = part.image_url.url;
            return u.startsWith("data:image/") ? { dataUrl: u } : { url: u };
          }
          const inline = part?.inline_data || part?.inlineData;
          if (inline?.data) {
            const mime = inline.mime_type || inline.mimeType || "image/png";
            return { dataUrl: `data:${mime};base64,${inline.data}` };
          }
          if (part?.b64_json) return { dataUrl: `data:image/png;base64,${part.b64_json}` };
          if (typeof part?.text === "string") {
            const found = extractImageFromTextContent(part.text);
            if (found) return found;
          }
        }
      }
      if (typeof msg.content === "string") {
        const found = extractImageFromTextContent(msg.content);
        if (found) return found;
      }
    }

    // 4. Direct top-level fields
    if (typeof data.image === "string") {
      return data.image.startsWith("data:image/")
        ? { dataUrl: data.image }
        : /^https?:\/\//i.test(data.image)
        ? { url: data.image }
        : { dataUrl: `data:image/png;base64,${data.image}` };
    }
    if (typeof data.url === "string" && /^https?:\/\//i.test(data.url)) {
      return { url: data.url };
    }
    return null;
  }

  async function callOpenAiImagesApi(cfg, prompt, ratio, signal) {
    const endpoint =
      cfg.protocol === "custom"
        ? cfg.baseUrl.trim()
        : normalizeOpenAiEndpoint(cfg.baseUrl, "/images/generations");
    const size = resolveOpenAiImageSize(ratio, cfg.model, cfg.size);
    const body = {
      model: cfg.model.trim(),
      prompt,
      n: 1,
    };
    if (size) body.size = size;

    const resp = await fetch(endpoint, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${cfg.apiKey.trim()}`,
      },
      body: JSON.stringify(body),
      signal,
    });
    const rawText = await resp.text();
    let json = null;
    try {
      json = JSON.parse(rawText);
    } catch (_) {}

    if (!resp.ok) {
      const errDetail = json?.error?.message || json?.message || rawText.slice(0, 240);
      throw new Error(`HTTP ${resp.status}: ${errDetail}`);
    }
    const found = extractImageFromGenericJson(json);
    if (!found) {
      throw new Error("接口返回成功，但未能从中解析出图片数据（请检查模型是否支持生图或切换协议）");
    }
    return found;
  }

  async function callOpenAiChatImageApi(cfg, prompt, ratio, coverDataUrl, signal) {
    const endpoint =
      cfg.protocol === "custom"
        ? cfg.baseUrl.trim()
        : normalizeOpenAiEndpoint(cfg.baseUrl, "/chat/completions");

    const content = coverDataUrl
      ? [
          { type: "text", text: `${prompt}\n\nUse the attached album cover image as subtle color palette and mood inspiration.` },
          { type: "image_url", image_url: { url: coverDataUrl } },
        ]
      : prompt;

    const body = {
      model: cfg.model.trim(),
      messages: [{ role: "user", content }],
    };
    if (endpoint.includes("openrouter.ai")) {
      body.modalities = ["image", "text"];
      body.image_config = { aspect_ratio: ratio };
    }

    const resp = await fetch(endpoint, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${cfg.apiKey.trim()}`,
      },
      body: JSON.stringify(body),
      signal,
    });
    const rawText = await resp.text();
    let json = null;
    try {
      json = JSON.parse(rawText);
    } catch (_) {}

    if (!resp.ok) {
      const errDetail = json?.error?.message || json?.message || rawText.slice(0, 240);
      throw new Error(`HTTP ${resp.status}: ${errDetail}`);
    }
    const found = extractImageFromGenericJson(json);
    if (!found) {
      const replyPreview =
        typeof json?.choices?.[0]?.message?.content === "string"
          ? json.choices[0].message.content.slice(0, 140)
          : "";
      throw new Error(
        `模型未返回图片${replyPreview ? `（文本回复：${replyPreview}）` : "，请确认所填模型具备图像生成能力"}`
      );
    }
    return found;
  }

  async function callGeminiNativeImageApi(cfg, prompt, ratio, coverDataUrl, signal) {
    const base = (cfg.baseUrl || "https://generativelanguage.googleapis.com")
      .trim()
      .replace(/\/+$/, "");
    const model = cfg.model.trim();
    const apiKey = cfg.apiKey.trim();

    if (/^imagen/i.test(model)) {
      const endpoint = `${base}/v1beta/models/${encodeURIComponent(model)}:predict?key=${encodeURIComponent(apiKey)}`;
      const resp = await fetch(endpoint, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          instances: [{ prompt }],
          parameters: { sampleCount: 1, aspectRatio: ratio },
        }),
        signal,
      });
      const rawText = await resp.text();
      let json = null;
      try {
        json = JSON.parse(rawText);
      } catch (_) {}
      if (!resp.ok) {
        throw new Error(`HTTP ${resp.status}: ${json?.error?.message || rawText.slice(0, 240)}`);
      }
      const found = extractImageFromGenericJson(json);
      if (!found) throw new Error("Imagen 接口未返回图片数据");
      return found;
    }

    const endpoint = base.includes(":generateContent")
      ? `${base}${base.includes("?") ? "&" : "?"}key=${encodeURIComponent(apiKey)}`
      : `${base}/v1beta/models/${encodeURIComponent(model)}:generateContent?key=${encodeURIComponent(apiKey)}`;

    const parts = [{ text: prompt }];
    if (coverDataUrl) {
      const m = coverDataUrl.match(/^data:([^;]+);base64,(.+)$/);
      if (m) {
        parts.push({ inlineData: { mimeType: m[1], data: m[2] } });
      }
    }

    const sendReq = async (includeImageConfig) => {
      const generationConfig = { responseModalities: ["TEXT", "IMAGE"] };
      if (includeImageConfig) {
        generationConfig.imageConfig = { aspectRatio: ratio };
      }
      const resp = await fetch(endpoint, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          contents: [{ role: "user", parts }],
          generationConfig,
        }),
        signal,
      });
      const rawText = await resp.text();
      let json = null;
      try {
        json = JSON.parse(rawText);
      } catch (_) {}
      return { resp, rawText, json };
    };

    let result = await sendReq(true);
    if (
      !result.resp.ok &&
      result.resp.status === 400 &&
      /imageConfig|aspectRatio|Unknown name/i.test(result.rawText)
    ) {
      result = await sendReq(false);
    }

    if (!result.resp.ok) {
      throw new Error(
        `HTTP ${result.resp.status}: ${result.json?.error?.message || result.rawText.slice(0, 240)}`
      );
    }
    const found = extractImageFromGenericJson(result.json);
    if (!found) {
      const textReply = result.json?.candidates?.[0]?.content?.parts
        ?.map((p) => p.text || "")
        .join(" ")
        .trim()
        .slice(0, 140);
      throw new Error(
        `Gemini 未返回图像${textReply ? `（模型返回：${textReply}）` : "，请确认模型支持图像输出"}`
      );
    }
    return found;
  }

  async function resolveAiResultToDataUrl(result) {
    if (result.dataUrl) return result.dataUrl;
    if (!result.url) throw new Error("未获得有效图片地址");

    // Try existing backend cover_proxy first so image can be drawn to Canvas without CORS taint
    const candidates = [
      resolveApiUrl(`/api/cover_proxy?url=${encodeURIComponent(result.url)}`),
      result.url,
    ];
    for (const candidateUrl of candidates) {
      try {
        const resp = await fetch(candidateUrl);
        if (!resp.ok) continue;
        const blob = await resp.blob();
        if (!blob || blob.size === 0) continue;
        const dataUrl = await new Promise((resolve, reject) => {
          const reader = new FileReader();
          reader.onload = () => resolve(reader.result);
          reader.onerror = reject;
          reader.readAsDataURL(blob);
        });
        if (typeof dataUrl === "string" && dataUrl.startsWith("data:")) {
          return dataUrl;
        }
      } catch (_) {}
    }
    return result.url;
  }

  function applyAiImageAsCanvasBg(srcUrl) {
    if (!srcUrl) return;
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => {
      state.studio.aiBgImg = img;
      state.studio.aiBgUrl = srcUrl;
      syncAiConfigUI();
      setStudioStageMode("canvas");
      renderLyricCard();
      showToast("已将 AI 图像设为词笺艺术底图，可调节柔化遮罩滑块", "success");
    };
    img.onerror = () => {
      showToast("无法将此远程图片载入 Canvas（可能受跨域限制）", "error");
    };
    img.src = srcUrl;
  }

  function applyAiImageAsCover(srcUrl) {
    if (!srcUrl) return;
    if (state.studio.coverStyle === "none") {
      state.studio.coverStyle = "square";
      if ($("studioCoverStyleSelect")) $("studioCoverStyleSelect").value = "square";
    }
    loadStudioCover(srcUrl);
    setStudioStageMode("canvas");
    showToast("已将 AI 图像应用为词笺封面图", "success");
  }

  function readAiConfigFromInputs() {
    const cfg = state.studio.aiConfig;
    cfg.protocol = $("aiProtocolSelect")?.value || "openai_images";
    cfg.baseUrl = ($("aiBaseUrlInput")?.value || "").trim();
    cfg.apiKey = ($("aiApiKeyInput")?.value || "").trim();
    cfg.model = ($("aiModelInput")?.value || "").trim();
    cfg.size = $("aiSizeSelect")?.value || "auto";
    cfg.style = $("aiStyleSelect")?.value || "auto";
    cfg.useCoverRef = Boolean($("aiUseCoverRefCheck")?.checked);
    return cfg;
  }

  async function generateAiLyricCard() {
    if (state.studio.aiGenerating) return;

    const cfg = readAiConfigFromInputs();
    if (!cfg.baseUrl || !cfg.apiKey || !cfg.model) {
      if ($("aiApiConfigDetails")) $("aiApiConfigDetails").open = true;
      setAiStatusBanner("请先完整填写 API 地址、API Key 与生图模型名称（可使用上方快捷预设）", "error");
      showToast("请先配置生图模型 API 参数", "error");
      return;
    }
    persistAiConfig();

    let prompt = ($("aiPromptTextarea")?.value || "").trim();
    if (!prompt) {
      prompt = buildAiLyricPrompt();
      if ($("aiPromptTextarea")) $("aiPromptTextarea").value = prompt;
    }

    const controller = new AbortController();
    state.studio.aiGenerating = true;
    state.studio.aiAbortController = controller;

    $("aiGenerateBtn").disabled = true;
    $("aiGenerateBtn").textContent = "正在绘制歌词卡...";
    $("aiCancelGenBtn").style.display = "inline-flex";
    setAiStatusBanner(`正在请求 ${cfg.model} 生成${cfg.genMode === "art_bg" ? "意境底图" : "艺术歌词卡"}...`, "info");

    setStudioStageMode("ai");
    if ($("studioAiEmptyHint")) $("studioAiEmptyHint").style.display = "none";
    if ($("studioAiLoadingOverlay")) $("studioAiLoadingOverlay").style.display = "flex";
    if ($("studioAiLoadingText")) {
      $("studioAiLoadingText").textContent =
        cfg.genMode === "art_bg"
          ? `正在用 ${cfg.model} 绘制意境底图...`
          : `正在用 ${cfg.model} 绘制完整艺术歌词卡...`;
    }

    try {
      const coverDataUrl = cfg.useCoverRef ? getStudioCoverDataUrl(512) : null;
      const ratio = state.studio.ratio || "3:4";
      let rawResult = null;

      if (cfg.protocol === "gemini_native") {
        rawResult = await callGeminiNativeImageApi(cfg, prompt, ratio, coverDataUrl, controller.signal);
      } else if (cfg.protocol === "openai_chat") {
        rawResult = await callOpenAiChatImageApi(cfg, prompt, ratio, coverDataUrl, controller.signal);
      } else {
        rawResult = await callOpenAiImagesApi(cfg, prompt, ratio, controller.signal);
      }

      const dataUrl = await resolveAiResultToDataUrl(rawResult);
      const item = {
        id: `ai_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`,
        url: rawResult.url || dataUrl,
        dataUrl,
        mode: cfg.genMode || "full_card",
        model: cfg.model,
        style: cfg.style,
        ratio,
        prompt,
      };

      state.studio.aiHistory.unshift(item);
      if (state.studio.aiHistory.length > 8) state.studio.aiHistory.pop();
      state.studio.aiActiveId = item.id;
      renderAiHistoryStrip();

      if (cfg.genMode === "art_bg") {
        applyAiImageAsCanvasBg(dataUrl);
        setAiStatusBanner("意境底图生成完成，已自动叠入乐笺高清矢量排版！", "success");
      } else {
        setStudioStageMode("ai");
        setAiStatusBanner("AI 歌词卡生成完成！可直接点击右上角「导出高清 PNG」或「复制图片」。", "success");
        showToast("AI 歌词卡生成成功", "success");
      }
      if ($("aiApiConfigDetails")) $("aiApiConfigDetails").open = false;
    } catch (err) {
      if (err?.name === "AbortError") {
        setAiStatusBanner("已取消本次生图请求", "info");
        showToast("已取消生图", "info");
      } else {
        const isCors = /Failed to fetch|NetworkError|Load failed/i.test(String(err?.message || ""));
        const msg = isCors
          ? `请求被浏览器拦截或网络不可达（常见原因：该 API 服务端未开启浏览器 CORS 跨域头，或地址填写有误）。建议改用支持前端直连的接口（如 Gemini、OpenRouter、硅基流动或支持 CORS 的中转站）。原始错误：${err.message}`
          : `生图失败：${err.message}`;
        setAiStatusBanner(msg, "error");
        showToast("AI 生图调用失败，请查看下方提示", "error", 4200);
      }
      setStudioStageMode(state.studio.stageMode);
    } finally {
      state.studio.aiGenerating = false;
      state.studio.aiAbortController = null;
      $("aiGenerateBtn").disabled = false;
      $("aiGenerateBtn").textContent = "✨ 调用生图模型生成歌词卡";
      $("aiCancelGenBtn").style.display = "none";
      if ($("studioAiLoadingOverlay")) $("studioAiLoadingOverlay").style.display = "none";
    }
  }

  function exportStudioPng(copyToClipboard = false) {
    const s = state.studio;

    // Export / Copy active AI Poster when in AI stage mode
    if (s.stageMode === "ai") {
      const activeAi = getActiveAiItem();
      if (!activeAi) {
        showToast("当前尚未生成 AI 词笺作品", "info");
        return;
      }
      const src = activeAi.dataUrl || activeAi.url;
      const safeName = `${s.artist || "乐笺"}-${s.title || "AI词卡"}`.replace(/[\\/:*?"<>|]/g, "_");

      const img = new Image();
      img.crossOrigin = "anonymous";
      img.onload = () => {
        const off = document.createElement("canvas");
        off.width = img.naturalWidth || img.width;
        off.height = img.naturalHeight || img.height;
        off.getContext("2d").drawImage(img, 0, 0);

        if (copyToClipboard && navigator.clipboard && window.ClipboardItem) {
          off.toBlob(async (blob) => {
            if (!blob) return;
            try {
              await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
              showToast("AI 歌词卡已复制至剪贴板", "success");
            } catch (e) {
              showToast(`复制失败，请使用导出 PNG：${e.message}`, "error");
            }
          }, "image/png");
          return;
        }
        try {
          const link = document.createElement("a");
          link.download = `${safeName}.png`;
          link.href = off.toDataURL("image/png");
          link.click();
          showToast(`已导出 AI 歌词卡：${safeName}.png`, "success");
        } catch (_) {
          window.open(src, "_blank", "noopener");
        }
      };
      img.onerror = () => {
        if (copyToClipboard) {
          showToast("无法直接复制跨域图片，请右键图片保存或导出", "error");
        } else {
          const link = document.createElement("a");
          link.download = `${safeName}.png`;
          link.href = src;
          link.target = "_blank";
          link.click();
        }
      };
      img.src = src;
      return;
    }

    const offscreen = document.createElement("canvas");
    renderLyricCard(offscreen, s.exportScale);

    if (copyToClipboard && navigator.clipboard && window.ClipboardItem) {
      offscreen.toBlob(async (blob) => {
        if (!blob) return;
        try {
          await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
          showToast("高清词卡已复制至剪贴板", "success");
        } catch (e) {
          showToast(`复制失败，请使用导出 PNG：${e.message}`, "error");
        }
      }, "image/png");
      return;
    }

    const link = document.createElement("a");
    const safeName = `${s.artist || "乐笺"}-${s.title || "词卡"}-${s.template}`.replace(/[\\/:*?"<>|]/g, "_");
    link.download = `${safeName}.png`;
    link.href = offscreen.toDataURL("image/png");
    link.click();
    showToast(`已导出高清词卡：${safeName}.png`, "success");
  }

  // --------------------------------------------------------------------------
  // Event Bindings
  // --------------------------------------------------------------------------
  function bindEvents() {
    // Navigation tabs
    document.querySelectorAll(".nav-tab").forEach((btn) => {
      btn.addEventListener("click", () => switchTab(btn.dataset.tab));
    });

    $("headerAccountChip").addEventListener("click", () => switchTab("account"));

    // UI Switcher (cached in localStorage)
    $("switchClassicBtn").addEventListener("click", () => {
      localStorage.setItem(STORAGE.UI_MODE, "classic");
      location.href = "/?ui=classic";
    });

    // Shutdown server
    $("shutdownBtn").addEventListener("click", async () => {
      if (!confirm("确定要安全关闭本地 KwDownload 后台服务吗？")) return;
      try {
        await apiPost("/api/shutdown");
        showToast("后台服务正在关闭...", "info");
      } catch (_) {}
    });

    // Search
    $("searchForm").addEventListener("submit", (e) => {
      e.preventDefault();
      performSearch(1);
    });
    $("prevPageBtn").addEventListener("click", () => performSearch(Math.max(1, state.searchPage - 1)));
    $("nextPageBtn").addEventListener("click", () => performSearch(state.searchPage + 1));

    // Download quality dropdowns (search header, playlist header, download modal)
    ["searchDownloadQualitySelect", "playlistDownloadQualitySelect", "dlModalQualitySelect"].forEach((id) => {
      const el = $(id);
      if (!el) return;
      fillQualitySelect(el, state.prefs.quality);
      el.addEventListener("change", () => {
        if (id === "dlModalQualitySelect") {
          updateModalQualityHint();
          return;
        }
        applyDownloadQuality(el.value);
      });
    });

    // Clicking the quality badge toggles whether single downloads ask for parameters first
    $("activeQualityBadge")?.addEventListener("click", () => {
      state.prefs.askElrc = !state.prefs.askElrc;
      savePrefs();
      showToast(
        state.prefs.askElrc
          ? "已设为每次下载前弹出参数设置（可按当前音质微调）"
          : `已设为直接下载 · 当前音质 ${QUALITY_LABELS[state.prefs.quality] || state.prefs.quality}`,
        "success"
      );
    });

    // Lyric-format badge is display-only; explain how to change it
    $("activeLyricFmtBadge")?.addEventListener("click", () => {
      showToast("歌词格式可在「下载参数设置」弹窗中切换（eLRC 逐字 / LRC 逐句）", "info");
    });

    // Select-All checkboxes on Search & Playlist ledgers
    $("searchSelectAllCheck")?.addEventListener("change", (e) => {
      toggleSelectAllInSource("search", e.target.checked);
    });
    $("playlistSelectAllCheck")?.addEventListener("change", (e) => {
      toggleSelectAllInSource("playlist", e.target.checked);
    });

    // Floating Contextual Batch Bar actions (NO parameters shown until user clicks Download!)
    $("batchSelectPageBtn")?.addEventListener("click", () => {
      const src = state.activeTab === "playlist" ? "playlist" : "search";
      toggleSelectAllInSource(src, true);
    });
    $("batchClearSelectionBtn")?.addEventListener("click", () => {
      const src = state.activeTab === "playlist" ? "playlist" : "search";
      getSelectionMap(src).clear();
      const container = $(src === "playlist" ? "playlistTracksBody" : "searchResultsBody");
      renderTrackLedger(container, getTracksForSource(src), src);
    });
    $("batchOpenDownloadModalBtn")?.addEventListener("click", () => {
      const src = state.activeTab === "playlist" ? "playlist" : "search";
      const tracks = Array.from(getSelectionMap(src).values());
      if (!tracks.length) return;
      openDownloadModal(tracks, src);
    });

    // Delegated actions & checkbox toggles on Search & Playlist ledgers
    ["searchResultsBody", "playlistTracksBody"].forEach((id) => {
      const el = $(id);
      el.addEventListener("change", (e) => {
        const cb = e.target.closest("input.track-select-check");
        if (!cb) return;
        toggleTrackSelection(cb.dataset.source, Number(cb.dataset.index), cb.checked);
      });
      el.addEventListener("click", (e) => {
        const btn = e.target.closest("button[data-act]");
        if (!btn) return;
        const track = getTrackBySource(btn.dataset.source, Number(btn.dataset.index));
        if (!track) return;
        const act = btn.dataset.act;
        if (act === "play") playOnlineTrack(track);
        else if (act === "download") initiateDownload(track);
        else if (act === "forge") openForgeModal(track);
        else if (act === "card") openSongInStudio(track);
      });
    });

    // Queue actions
    $("clearFinishedQueueBtn").addEventListener("click", () => {
      for (const [k, v] of state.downloadQueue.entries()) {
        if (v.status === "success" || v.status === "failed") state.downloadQueue.delete(k);
      }
      renderDownloadQueue();
    });
    $("downloadQueueList").addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-play-task]");
      if (!btn) return;
      const taskId = btn.dataset.playTask;
      const task = state.downloadQueue.get(taskId);
      if (!task) return;
      startAudioPlayback({
        songname: task.songname,
        singername: task.singername,
        cover: "",
        playUrl: resolveApiUrl(`/api/play_local?task_id=${encodeURIComponent(taskId)}`),
        isLocal: true,
      });
    });

    // Download Parameters Modal (Single & Batch)
    $("dlChoiceElrc").addEventListener("click", () => {
      state.pendingModalElrc = true;
      updateModalElrcSelection();
    });
    $("dlChoiceLrc").addEventListener("click", () => {
      state.pendingModalElrc = false;
      updateModalElrcSelection();
    });
    $("closeDownloadModalBtn").addEventListener("click", closeDownloadModal);
    $("cancelDownloadModalBtn").addEventListener("click", closeDownloadModal);
    $("confirmDownloadModalBtn").addEventListener("click", async () => {
      const tracks = state.pendingDownloadTracks.slice();
      const sourceTag = state.pendingDownloadSource;
      if (!tracks.length) return;

      const quality = $("dlModalQualitySelect").value;
      const embed = $("dlModalEmbedCheck").checked;
      const useElrc = state.pendingModalElrc;
      const remember = $("dlModalRememberCheck").checked;
      const isBatch = tracks.length > 1 || sourceTag !== null;

      state.prefs.quality = QUALITY_BY_VALUE[quality] ? quality : "flac";
      const appliedQuality = state.prefs.quality;
      state.prefs.elrc = useElrc;
      state.prefs.embed = embed;
      if (!isBatch && remember) state.prefs.askElrc = false;
      savePrefs();

      closeDownloadModal();

      if (!isBatch) {
        executeTrackDownload(tracks[0], appliedQuality, useElrc, embed);
        return;
      }

      showToast(
        `正在提交 ${tracks.length} 首曲目至下载队列（${QUALITY_SHORT_TAGS[appliedQuality] || appliedQuality} / ${useElrc ? "eLRC" : "LRC"}）...`,
        "info",
        2400
      );
      let okCount = 0;
      for (const t of tracks) {
        const ok = await executeTrackDownload(t, appliedQuality, useElrc, embed, { silentToast: true });
        if (ok) okCount++;
      }

      if (sourceTag) {
        getSelectionMap(sourceTag).clear();
        const container = $(sourceTag === "playlist" ? "playlistTracksBody" : "searchResultsBody");
        renderTrackLedger(container, getTracksForSource(sourceTag), sourceTag);
      }

      showToast(
        `批量下载已提交：成功加入队列 ${okCount}/${tracks.length} 首`,
        okCount > 0 ? "success" : "error",
        3800
      );
      if (okCount > 0) {
        $("downloadQueueBox")?.scrollIntoView({ behavior: "smooth", block: "nearest" });
      }
    });

    // Forge Modal
    $("closeForgeModalBtn").addEventListener("click", () => $("forgeModal").classList.remove("open"));
    $("forgeQualitySelect").addEventListener("change", (e) => {
      applyDownloadQuality(e.target.value, { silent: true });
      if (state.forgeTrack) forgeAndShow(state.forgeTrack, e.target.value);
    });
    $("copyForgeDirectBtn").addEventListener("click", () => {
      navigator.clipboard?.writeText($("forgeDirectUrl").value);
      showToast("音频直链已复制", "success");
    });
    $("copyForgeGatewayBtn").addEventListener("click", () => {
      navigator.clipboard?.writeText($("forgeGatewayUrl").value);
      showToast("网关签名链接已复制", "success");
    });

    // Playlists
    $("refreshPlaylistsBtn").addEventListener("click", loadUserPlaylists);
    $("playlistSidebarList").addEventListener("click", (e) => {
      const card = e.target.closest(".playlist-card");
      if (!card) return;
      loadPlaylistTracks(card.dataset.plId);
    });

    // Local Library
    $("refreshLibraryBtn").addEventListener("click", loadLocalAssets);
    $("libraryFilterInput").addEventListener("input", renderLocalAssets);
    $("libraryScopeGroup").addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-scope]");
      if (!btn) return;
      state.localScope = btn.dataset.scope;
      $("libraryScopeGroup").querySelectorAll(".segmented-item").forEach((b) => {
        b.classList.toggle("active", b === btn);
      });
      loadLocalAssets();
    });

    $("localAssetsGrid").addEventListener("click", async (e) => {
      const btn = e.target.closest("button[data-lib-act]");
      if (!btn) return;
      const act = btn.dataset.libAct;
      const audioPath = btn.dataset.path;
      const lrcPath = btn.dataset.lrc;
      const name = btn.dataset.name;

      if (act === "play") {
        playLocalAudio({ audio_path: audioPath, lrc_path: lrcPath, name });
      } else if (act === "card") {
        const parts = name.split(" - ");
        openSongInStudio({
          singername: parts.length > 1 ? parts[0].trim() : "本地典藏",
          songname: parts.length > 1 ? parts.slice(1).join(" - ").trim() : name,
          lrc_path: lrcPath,
          cover: "",
        });
      } else if (act === "embed") {
        state.embedTargetAsset = { audio_path: audioPath, lrc_path: lrcPath, name };
        $("embedTargetLabel").textContent = `目标音频：${name}`;
        $("embedLyricTextarea").value = "";
        $("embedModal").classList.add("open");
        if (lrcPath) {
          const res = await apiJson(`/api/lyrics/get?lrc_path=${encodeURIComponent(lrcPath)}`);
          if (res.status === "success") $("embedLyricTextarea").value = res.lyrics || "";
        }
      }
    });

    $("closeEmbedModalBtn").addEventListener("click", () => $("embedModal").classList.remove("open"));
    $("cancelEmbedModalBtn").addEventListener("click", () => $("embedModal").classList.remove("open"));
    $("confirmEmbedModalBtn").addEventListener("click", async () => {
      if (!state.embedTargetAsset) return;
      const lrcText = $("embedLyricTextarea").value.trim();
      const payload = { audio_path: state.embedTargetAsset.audio_path };
      if (lrcText) payload.lrc_text = lrcText;
      const res = await apiPost("/api/embed_lyrics", payload);
      if (res.ok) {
        showToast("歌词已成功内嵌至音频标签", "success");
        $("embedModal").classList.remove("open");
        loadLocalAssets();
      } else {
        showToast(res.message || "内嵌失败", "error");
      }
    });

    $("batchEmbedBtn").addEventListener("click", async () => {
      const targets = state.localAssets.filter(
        (a) => a.supported && a.has_lrc && !a.has_embedded && a.audio_path
      );
      if (!targets.length) {
        showToast("当前没有待内嵌外置歌词的音频文件", "info");
        return;
      }
      let okCount = 0;
      for (const a of targets) {
        const res = await apiPost("/api/embed_lyrics", { audio_path: a.audio_path });
        if (res.ok) okCount++;
      }
      showToast(`批量内嵌完成：成功 ${okCount}/${targets.length} 首`, "success");
      loadLocalAssets();
    });

    // Account & Paths
    $("refreshAccountBtn").addEventListener("click", refreshAccountAndPaths);
    $("startQrLoginBtn").addEventListener("click", startQrLogin);
    $("cancelQrBtn").addEventListener("click", () => {
      stopQrPolling();
      $("qrStageBox").style.display = "none";
    });
    $("registerDeviceBtn").addEventListener("click", async () => {
      const res = await apiPost("/api/auth/register-device");
      showToast(res.message || "操作完成", res.status === "success" ? "success" : "error");
      refreshAccountAndPaths();
    });
    $("refreshTokenBtn").addEventListener("click", async () => {
      const res = await apiPost("/api/auth/refresh-token");
      showToast(res.message || "操作完成", res.status === "success" ? "success" : "error");
      refreshAccountAndPaths();
    });
    $("claimVipBtn").addEventListener("click", async () => {
      const res = await apiPost("/api/claim_vip");
      showToast(res.message || "操作完成", res.status === "success" ? "success" : "error", 4500);
    });
    $("saveGatewayBtn").addEventListener("click", async () => {
      const gateway_url = $("gatewayUrlInput").value.trim();
      const res = await apiPost("/api/config/save", { gateway_url });
      showToast(res.message || "操作完成", res.status === "success" ? "success" : "error");
      if (res.status === "success") refreshAccountAndPaths();
    });
    $("browseNormalDirBtn").addEventListener("click", async () => {
      const res = await apiJson("/api/select_dir");
      if (res.status === "success" && res.path) $("normalDirInput").value = res.path;
      else if (res.message) showToast(res.message, "info");
    });
    $("browseSplitDirBtn").addEventListener("click", async () => {
      const res = await apiJson("/api/select_dir");
      if (res.status === "success" && res.path) $("splitDirInput").value = res.path;
      else if (res.message) showToast(res.message, "info");
    });
    $("savePathsBtn").addEventListener("click", async () => {
      const res = await apiPost("/api/paths/config", {
        download_dir: $("normalDirInput").value.trim(),
        split_download_dir: $("splitDirInput").value.trim(),
      });
      showToast(res.message || "已保存", res.status === "success" ? "success" : "error");
      refreshAccountAndPaths();
    });
    $("moveNormalDirBtn").addEventListener("click", async () => {
      const dest_dir = $("normalDirInput").value.trim();
      if (!dest_dir || !confirm(`确定将现有普通下载曲库迁移至：${dest_dir} ？`)) return;
      const res = await apiPost("/api/move_assets", { kind: "normal", dest_dir });
      showToast(res.message || "迁移完成", res.status === "success" ? "success" : "error");
    });
    $("moveSplitDirBtn").addEventListener("click", async () => {
      const dest_dir = $("splitDirInput").value.trim();
      if (!dest_dir || !confirm(`确定将现有伴奏分离目录迁移至：${dest_dir} ？`)) return;
      const res = await apiPost("/api/move_assets", { kind: "split", dest_dir });
      showToast(res.message || "迁移完成", res.status === "success" ? "success" : "error");
    });

    // Audio Player Dock & Karaoke Drawer
    const audio = $("audioPlayer");
    $("dockPlayPauseBtn").addEventListener("click", () => {
      if (!audio.src) {
        showToast("请先选择一首曲目试听", "info");
        return;
      }
      if (audio.paused) audio.play();
      else audio.pause();
    });

    audio.addEventListener("play", () => {
      state.isPlaying = true;
      $("dockPlayIcon").style.display = "none";
      $("dockPauseIcon").style.display = "block";
      $("dockDisc").classList.add("spinning");
      if (!state.karaokeRaf) state.karaokeRaf = requestAnimationFrame(updateKaraokeFrame);
    });
    audio.addEventListener("pause", () => {
      state.isPlaying = false;
      $("dockPlayIcon").style.display = "block";
      $("dockPauseIcon").style.display = "none";
      $("dockDisc").classList.remove("spinning");
    });
    audio.addEventListener("timeupdate", () => {
      const cur = audio.currentTime || 0;
      const dur = audio.duration || 0;
      $("dockCurrentTime").textContent = formatDuration(cur);
      $("dockTotalTime").textContent = formatDuration(dur);
      if (dur > 0) {
        $("dockSeekRange").value = Math.round((cur / dur) * 1000);
      }
    });
    $("dockSeekRange").addEventListener("input", (e) => {
      const dur = audio.duration || 0;
      if (dur > 0) {
        audio.currentTime = (Number(e.target.value) / 1000) * dur;
      }
    });

    $("dockOpenKaraokeBtn").addEventListener("click", () => {
      $("karaokeDrawer").classList.add("open");
      $("karaokeDrawer").setAttribute("aria-hidden", "false");
    });
    $("closeKaraokeBtn").addEventListener("click", () => {
      $("karaokeDrawer").classList.remove("open");
      $("karaokeDrawer").setAttribute("aria-hidden", "true");
    });
    $("dockSendToStudioBtn").addEventListener("click", () => {
      if (state.currentTrack) openSongInStudio(state.currentTrack);
      else switchTab("studio");
    });
    $("karaokeToStudioBtn").addEventListener("click", () => {
      $("karaokeDrawer").classList.remove("open");
      if (state.currentTrack) openSongInStudio(state.currentTrack);
      else switchTab("studio");
    });
    $("dockDownloadNowBtn").addEventListener("click", () => {
      if (state.currentTrack && !state.currentTrack.isLocal) {
        initiateDownload(state.currentTrack);
      }
    });

    // Adjustable online audition quality (Player Dock & Karaoke Drawer synced)
    $("dockPlayQualitySelect")?.addEventListener("change", (e) => {
      switchPlaybackQuality(e.target.value);
    });
    $("karaokePlayQualitySelect")?.addEventListener("change", (e) => {
      switchPlaybackQuality(e.target.value);
    });

    // Clicking inside KARAOKE DRAWER seeks playback (intentional!)
    $("karaokeLyricsScroll").addEventListener("click", (e) => {
      const lineEl = e.target.closest(".k-line[data-li]");
      if (!lineEl) return;
      const li = Number(lineEl.dataset.li);
      const line = state.playbackLyrics[li];
      if (line && Number.isFinite(line.time) && audio.src) {
        audio.currentTime = line.time;
        if (audio.paused) audio.play();
      }
    });

    // ---------------- Studio Controls ----------------
    // Clicking inside STUDIO LYRIC PICKER NEVER seeks audio! Only selects lines for card.
    $("studioLyricPicker").addEventListener("click", (e) => {
      e.stopPropagation();
      const heroBtn = e.target.closest("button[data-hero-pos]");
      if (heroBtn) {
        const pos = Number(heroBtn.dataset.heroPos);
        state.studio.heroIndex = state.studio.heroIndex === pos ? -1 : pos;
        renderStudioLyricPicker();
        renderLyricCard();
        return;
      }
      const row = e.target.closest(".lyric-pick-row[data-pick-idx]");
      if (!row) return;
      const idx = Number(row.dataset.pickIdx);
      if (state.studio.selectedIndices.has(idx)) {
        state.studio.selectedIndices.delete(idx);
      } else {
        state.studio.selectedIndices.add(idx);
      }
      syncSelectedLinesToTextarea();
      renderStudioLyricPicker();
      renderLyricCard();
    });

    $("studioCustomLyrics").addEventListener("input", (e) => {
      const lines = e.target.value.split(/\r?\n/);
      state.studio.customLines = lines;
      $("studioLineCountLabel").textContent = `${lines.filter((x) => x.trim()).length} 行`;
      renderLyricCard();
    });

    $("studioUsePlayingBtn").addEventListener("click", () => {
      if (!state.currentTrack) {
        showToast("当前未在播放歌曲", "info");
        return;
      }
      openSongInStudio(state.currentTrack);
    });

    $("studioPickPlayingLineBtn").addEventListener("click", () => {
      if (!state.playbackLyrics.length || state.activeLyricIndex < 0) {
        showToast("当前没有正在同步的播放歌词句", "info");
        return;
      }
      const idx = state.activeLyricIndex;
      const slice = state.playbackLyrics.slice(Math.max(0, idx - 1), idx + 3).map((l) => l.text);
      state.studio.customLines = slice;
      $("studioCustomLyrics").value = slice.join("\n");
      $("studioLineCountLabel").textContent = `${slice.length} 行`;
      renderLyricCard();
      showToast("已摘录当前播放片段", "success");
    });

    $("studioClearLinesBtn").addEventListener("click", () => {
      state.studio.selectedIndices.clear();
      state.studio.heroIndex = -1;
      state.studio.customLines = [];
      $("studioCustomLyrics").value = "";
      $("studioLineCountLabel").textContent = "0 行";
      renderStudioLyricPicker();
      renderLyricCard();
    });

    // Quick search inside Lyric Studio
    const runStudioQuickSearch = async () => {
      const kw = $("studioQuickSearchInput").value.trim();
      if (!kw) return;
      const box = $("studioQuickSearchResults");
      box.style.display = "block";
      box.innerHTML = `<div style="font-size:12px; color:var(--ink-2); padding:6px;">搜索中...</div>`;
      try {
        const res = await apiJson(`/api/search?keyword=${encodeURIComponent(kw)}&page=1&pagesize=6`);
        const list = (res?.data?.info || res?.data?.lists || []).slice(0, 6).map((x, i) => normalizeTrack(x, i));
        if (!list.length) {
          box.innerHTML = `<div style="font-size:12px; color:var(--ink-2); padding:6px;">无结果</div>`;
          return;
        }
        box.innerHTML = list
          .map(
            (t, i) => `
            <button type="button" class="btn btn-xs" style="margin:3px 4px 3px 0;" data-qs-idx="${i}">
              ${escapeHtml(t.songname)} · ${escapeHtml(t.singername)}
            </button>`
          )
          .join("");
        box.onclick = (ev) => {
          const b = ev.target.closest("button[data-qs-idx]");
          if (!b) return;
          box.style.display = "none";
          openSongInStudio(list[Number(b.dataset.qsIdx)]);
        };
      } catch (_) {
        box.innerHTML = `<div style="font-size:12px; color:var(--vermilion); padding:6px;">搜索失败</div>`;
      }
    };
    $("studioQuickSearchBtn").addEventListener("click", runStudioQuickSearch);
    $("studioQuickSearchInput").addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        runStudioQuickSearch();
      }
    });

    // Template, Ratio, Palette, Align, Font, Export Scale buttons
    $("studioTemplateGrid").addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-template]");
      if (!btn) return;
      state.studio.template = btn.dataset.template;
      $("studioTemplateGrid").querySelectorAll(".template-btn").forEach((b) => b.classList.toggle("active", b === btn));
      renderLyricCard();
    });

    $("studioRatioGroup").addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-ratio]");
      if (!btn) return;
      state.studio.ratio = btn.dataset.ratio;
      $("studioRatioGroup").querySelectorAll(".segmented-item").forEach((b) => b.classList.toggle("active", b === btn));
      renderLyricCard();
    });

    $("studioPaletteRow").addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-palette]");
      if (!btn) return;
      state.studio.palette = btn.dataset.palette;
      $("studioPaletteRow").querySelectorAll(".swatch-btn").forEach((b) => b.classList.toggle("active", b === btn));
      renderLyricCard();
    });

    $("studioAlignGroup").addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-align]");
      if (!btn) return;
      state.studio.align = btn.dataset.align;
      $("studioAlignGroup").querySelectorAll(".segmented-item").forEach((b) => b.classList.toggle("active", b === btn));
      renderLyricCard();
    });

    $("studioFontGroup").addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-font]");
      if (!btn) return;
      state.studio.font = btn.dataset.font;
      $("studioFontGroup").querySelectorAll(".segmented-item").forEach((b) => b.classList.toggle("active", b === btn));
      renderLyricCard();
    });

    document.querySelectorAll("[data-export-scale]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.studio.exportScale = Number(btn.dataset.exportScale);
        document.querySelectorAll("[data-export-scale]").forEach((b) => b.classList.toggle("active", b === btn));
      });
    });

    // Sliders
    $("studioFontSizeRange").addEventListener("input", (e) => {
      state.studio.fontSize = Number(e.target.value);
      $("studioFontSizeVal").textContent = `${state.studio.fontSize}px`;
      renderLyricCard();
    });
    $("studioLineHeightRange").addEventListener("input", (e) => {
      state.studio.lineHeight = Number(e.target.value) / 100;
      $("studioLineHeightVal").textContent = state.studio.lineHeight.toFixed(2);
      renderLyricCard();
    });
    $("studioMarginRange").addEventListener("input", (e) => {
      state.studio.marginPct = Number(e.target.value);
      $("studioMarginVal").textContent = `${state.studio.marginPct}%`;
      renderLyricCard();
    });
    $("studioGrainRange").addEventListener("input", (e) => {
      state.studio.grain = Number(e.target.value);
      $("studioGrainVal").textContent = `${state.studio.grain}%`;
      renderLyricCard();
    });

    // AI Background veil slider & clear
    $("studioAiBgDimRange")?.addEventListener("input", (e) => {
      state.studio.aiBgDim = Number(e.target.value);
      $("studioAiBgDimVal").textContent = `${state.studio.aiBgDim}%`;
      renderLyricCard();
    });
    $("studioClearAiBgBtn")?.addEventListener("click", () => {
      state.studio.aiBgImg = null;
      state.studio.aiBgUrl = "";
      syncAiConfigUI();
      renderLyricCard();
      showToast("已清除 AI 意境底图", "info");
    });

    // Metadata & Toggles
    $("studioTitleInput").addEventListener("input", (e) => {
      state.studio.title = e.target.value;
      renderLyricCard();
    });
    $("studioArtistInput").addEventListener("input", (e) => {
      state.studio.artist = e.target.value;
      renderLyricCard();
    });
    $("studioNoteInput").addEventListener("input", (e) => {
      state.studio.note = e.target.value;
      renderLyricCard();
    });
    $("studioSealInput").addEventListener("input", (e) => {
      state.studio.sealText = e.target.value;
      renderLyricCard();
    });
    $("studioCoverStyleSelect").addEventListener("change", (e) => {
      state.studio.coverStyle = e.target.value;
      renderLyricCard();
    });
    $("studioShowSealCheck").addEventListener("change", (e) => {
      state.studio.showSeal = e.target.checked;
      renderLyricCard();
    });
    $("studioShowWaveCheck").addEventListener("change", (e) => {
      state.studio.showWave = e.target.checked;
      renderLyricCard();
    });
    $("studioShowDateCheck").addEventListener("change", (e) => {
      state.studio.showDate = e.target.checked;
      renderLyricCard();
    });
    $("studioShowQuoteMarkCheck").addEventListener("change", (e) => {
      state.studio.showQuoteMark = e.target.checked;
      renderLyricCard();
    });

    $("studioCoverUpload").addEventListener("change", (e) => {
      const file = e.target.files?.[0];
      if (!file) return;
      const reader = new FileReader();
      reader.onload = () => loadStudioCover(reader.result);
      reader.readAsDataURL(file);
    });

    // ---------------- AI Image Generation Studio Controls ----------------
    const scrollToAiSheet = () => {
      const sheet = $("studioAiControlSheet");
      if (!sheet) return;
      sheet.scrollIntoView({ behavior: "smooth", block: "start" });
      const cfg = state.studio.aiConfig;
      if (!cfg.baseUrl || !cfg.apiKey) {
        if ($("aiApiConfigDetails")) $("aiApiConfigDetails").open = true;
      }
    };

    $("studioJumpAiBtn")?.addEventListener("click", scrollToAiSheet);
    $("studioAiEmptyCtaBtn")?.addEventListener("click", scrollToAiSheet);

    $("studioStageModeGroup")?.addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-stage-mode]");
      if (!btn) return;
      setStudioStageMode(btn.dataset.stageMode);
    });

    $("studioApplyAiBgBtn")?.addEventListener("click", () => {
      const active = getActiveAiItem();
      if (!active) return;
      applyAiImageAsCanvasBg(active.dataUrl || active.url);
    });

    $("studioApplyAiCoverBtn")?.addEventListener("click", () => {
      const active = getActiveAiItem();
      if (!active) return;
      applyAiImageAsCover(active.dataUrl || active.url);
    });

    $("studioAiHistoryStrip")?.addEventListener("click", (e) => {
      const itemBtn = e.target.closest("button[data-ai-hist-id]");
      if (!itemBtn) return;
      state.studio.aiActiveId = itemBtn.dataset.aiHistId;
      renderAiHistoryStrip();
      setStudioStageMode("ai");
    });

    $("aiPresetRow")?.addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-ai-preset]");
      if (!btn) return;
      const preset = AI_PRESETS[btn.dataset.aiPreset];
      if (!preset) return;
      state.studio.aiConfig.protocol = preset.protocol;
      state.studio.aiConfig.baseUrl = preset.baseUrl;
      state.studio.aiConfig.model = preset.model;
      syncAiConfigUI();
      showToast(`已填充 ${btn.textContent} 接口模板，填入 API Key 后即可生图`, "info");
    });

    $("aiToggleKeyVisBtn")?.addEventListener("click", () => {
      const inp = $("aiApiKeyInput");
      if (!inp) return;
      const isPwd = inp.type === "password";
      inp.type = isPwd ? "text" : "password";
      $("aiToggleKeyVisBtn").textContent = isPwd ? "隐藏" : "显示";
    });

    $("aiSaveConfigBtn")?.addEventListener("click", () => {
      readAiConfigFromInputs();
      persistAiConfig();
      if (state.studio.aiConfig.baseUrl && state.studio.aiConfig.apiKey && state.studio.aiConfig.model) {
        if ($("aiApiConfigDetails")) $("aiApiConfigDetails").open = false;
        showToast("生图 API 配置已保存在本机浏览器", "success");
      } else {
        showToast("配置已保存，请补全 API 地址、密钥与模型名称", "info");
      }
    });

    $("aiClearConfigBtn")?.addEventListener("click", () => {
      state.studio.aiConfig.apiKey = "";
      persistAiConfig();
      showToast("已清空本机保存的 API Key", "info");
    });

    $("aiGenModeGroup")?.addEventListener("click", (e) => {
      const btn = e.target.closest("button[data-ai-mode]");
      if (!btn) return;
      state.studio.aiConfig.genMode = btn.dataset.aiMode;
      persistAiConfig();
    });

    $("aiStyleSelect")?.addEventListener("change", () => {
      readAiConfigFromInputs();
      persistAiConfig();
    });

    $("aiUseCoverRefCheck")?.addEventListener("change", () => {
      readAiConfigFromInputs();
      persistAiConfig();
    });

    $("aiBuildPromptBtn")?.addEventListener("click", () => {
      readAiConfigFromInputs();
      $("aiPromptTextarea").value = buildAiLyricPrompt();
      showToast("已根据当前歌词与风格自动生成提示词，可继续自由微调", "success");
    });

    $("aiClearPromptBtn")?.addEventListener("click", () => {
      $("aiPromptTextarea").value = "";
    });

    $("aiGenerateBtn")?.addEventListener("click", generateAiLyricCard);
    $("aiCancelGenBtn")?.addEventListener("click", () => {
      if (state.studio.aiAbortController) {
        state.studio.aiAbortController.abort();
      }
    });

    // Randomize harmonious style pair
    $("studioRandomStyleBtn").addEventListener("click", () => {
      const templates = Object.keys(TEMPLATE_NAMES);
      const palettes = ["auto", "ivory", "obsidian", "prussian", "celadon", "terracotta"];
      const nextT = templates[Math.floor(Math.random() * templates.length)];
      const nextP = palettes[Math.floor(Math.random() * palettes.length)];
      state.studio.template = nextT;
      state.studio.palette = nextP;

      $("studioTemplateGrid").querySelectorAll(".template-btn").forEach((b) => {
        b.classList.toggle("active", b.dataset.template === nextT);
      });
      $("studioPaletteRow").querySelectorAll(".swatch-btn").forEach((b) => {
        b.classList.toggle("active", b.dataset.palette === nextP);
      });
      if (state.studio.stageMode === "ai") setStudioStageMode("canvas");
      else renderLyricCard();
    });

    $("studioExportPngBtn").addEventListener("click", () => exportStudioPng(false));
    $("studioCopyPngBtn").addEventListener("click", () => exportStudioPng(true));
    $("studioCopyTextBtn")?.addEventListener("click", async () => {
      const s = state.studio;
      const body = s.customLines.filter((l) => l.trim()).join("\n");
      const text = `《${s.title || "无题"}》\n— ${s.artist || "未知歌手"}\n\n${body}`;
      try {
        await navigator.clipboard.writeText(text);
        showToast("摘句文本已复制", "success");
      } catch (e) {
        showToast("复制失败，请手动复制文本框中的歌词", "error");
      }
    });
    $("studioPrintBtn")?.addEventListener("click", () => {
      if (state.studio.stageMode === "canvas") renderLyricCard();
      window.print();
    });

    // Version compatibility & decoupled API base settings
    $("checkCompatBtn")?.addEventListener("click", () => {
      window.KwVersionGuard?.checkCompatibility({ silentOnOk: false });
    });
    $("saveApiBaseBtn")?.addEventListener("click", () => {
      const val = ($("apiBaseInput")?.value || "").trim().replace(/\/+$/, "");
      try {
        if (val) localStorage.setItem("kw_api_base", val);
        else localStorage.removeItem("kw_api_base");
      } catch (_) {}
      showToast(val ? `后端 API 地址已设置为 ${val}` : "已恢复默认同源后端地址", "success");
      refreshAccountAndPaths();
      window.KwVersionGuard?.checkCompatibility({ silentOnOk: true });
    });
  }

  // --------------------------------------------------------------------------
  // Bootstrap
  // --------------------------------------------------------------------------
  function init() {
    syncPrefsUI();
    syncAiConfigUI();
    if (
      state.studio.aiConfig.baseUrl &&
      state.studio.aiConfig.apiKey &&
      state.studio.aiConfig.model &&
      $("aiApiConfigDetails")
    ) {
      $("aiApiConfigDetails").open = false;
    }
    syncSelectionUI();
    bindEvents();
    if ($("apiBaseInput") && window.KwVersionGuard) {
      $("apiBaseInput").value = window.KwVersionGuard.getApiBase();
    }
    refreshAccountAndPaths();
    // Wait briefly for HarmonyOS font load before initial Canvas draw
    if (document.fonts && document.fonts.ready) {
      document.fonts.ready.then(() => renderLyricCard());
    } else {
      renderLyricCard();
    }
  }

  document.addEventListener("DOMContentLoaded", init);
})();
