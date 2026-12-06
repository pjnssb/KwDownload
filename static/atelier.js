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
    ELRC: "kw_atelier_elrc",
    EMBED: "kw_atelier_embed",
    ASK_ELRC: "kw_atelier_ask_elrc",
  };

  const state = {
    activeTab: "search",
    searchKeyword: "",
    searchPage: 1,
    searchTracks: [],
    playlists: [],
    selectedPlaylistId: null,
    playlistTracks: [],
    localScope: "all",
    localAssets: [],
    downloadQueue: new Map(), // taskId -> task info
    queuePoller: null,
    pendingDownloadTrack: null,
    pendingModalElrc: true,
    embedTargetAsset: null,
    qrPollTimer: null,
    qrKey: null,

    // Playback state
    currentTrack: null,
    isPlaying: false,
    playbackLyrics: [], // [{time, duration, text, words:[{start,end,text}]}]
    playbackIsKrc: false,
    activeLyricIndex: -1,
    karaokeRaf: null,

    // Preferences
    prefs: {
      quality: localStorage.getItem(STORAGE.QUALITY) || "flac",
      elrc: localStorage.getItem(STORAGE.ELRC) !== "false",
      embed: localStorage.getItem(STORAGE.EMBED) !== "false",
      askElrc: localStorage.getItem(STORAGE.ASK_ELRC) !== "false",
    },

    // Lyric Card Studio State
    studio: {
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
    if (quality === "high") return track.hash_high || track.hash_flac || track.hash_320 || track.standard_hash || track.hash;
    if (quality === "super" || String(quality).startsWith("magic_")) {
      return track.hash_flac || track.hash_320 || track.standard_hash || track.hash;
    }
    if (quality === "flac") return track.hash_flac || track.hash_320 || track.standard_hash || track.hash;
    if (quality === "320") return track.hash_320 || track.standard_hash || track.hash;
    return track.standard_hash || track.hash || track.hash_320 || track.hash_flac;
  }

  // --------------------------------------------------------------------------
  // Navigation & UI Mode Switcher
  // --------------------------------------------------------------------------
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
  }

  function syncPrefsUI() {
    $("globalQualitySelect").value = state.prefs.quality;
    $("globalEmbedLyricsCheck").checked = state.prefs.embed;
    $("askBeforeDownloadCheck").checked = state.prefs.askElrc;

    $("fmtElrcBtn").classList.toggle("active", state.prefs.elrc);
    $("fmtLrcBtn").classList.toggle("active", !state.prefs.elrc);

    const qualityLabels = {
      flac: "FLAC 无损",
      high: "Hi-Res / HQ",
      super: "臻品 SUPER",
      "320": "320k HQ",
      "128": "128k MP3",
      magic_acappella: "伴奏分离",
    };
    $("activeQualityBadge").textContent = qualityLabels[state.prefs.quality] || state.prefs.quality;
    $("activeLyricFmtBadge").textContent = state.prefs.elrc ? "eLRC 逐字" : "LRC 逐句";
  }

  function savePrefs() {
    localStorage.setItem(STORAGE.QUALITY, state.prefs.quality);
    localStorage.setItem(STORAGE.ELRC, String(state.prefs.elrc));
    localStorage.setItem(STORAGE.EMBED, String(state.prefs.embed));
    localStorage.setItem(STORAGE.ASK_ELRC, String(state.prefs.askElrc));
    syncPrefsUI();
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
      return;
    }

    container.innerHTML = tracks
      .map((t, i) => {
        const isCurrent =
          state.currentTrack &&
          state.currentTrack.standard_hash &&
          state.currentTrack.standard_hash === t.standard_hash;
        const tags = [];
        if (t.hash_high) tags.push(`<span class="tag tag-vermilion">HR</span>`);
        if (t.hash_flac) tags.push(`<span class="tag tag-brass">FLAC</span>`);
        if (t.hash_320) tags.push(`<span class="tag">320K</span>`);
        if (!tags.length) tags.push(`<span class="tag">MP3</span>`);

        return `
          <div class="track-row ${isCurrent ? "playing" : ""}" data-source="${sourceTag}" data-index="${i}">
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
  }

  function getTrackBySource(source, idx) {
    if (source === "search") return state.searchTracks[idx] || null;
    if (source === "playlist") return state.playlistTracks[idx] || null;
    return null;
  }

  // --------------------------------------------------------------------------
  // Download Flow with eLRC Word-by-Word Prompt
  // --------------------------------------------------------------------------
  function initiateDownload(track) {
    if (!track) return;
    if (state.prefs.askElrc) {
      openDownloadModal(track);
    } else {
      executeTrackDownload(track, state.prefs.quality, state.prefs.elrc, state.prefs.embed);
    }
  }

  function openDownloadModal(track) {
    state.pendingDownloadTrack = track;
    state.pendingModalElrc = state.prefs.elrc;

    $("dlModalSongName").textContent = track.songname;
    $("dlModalArtistName").textContent = track.singername;
    $("dlModalQualitySelect").value = state.prefs.quality;
    $("dlModalEmbedCheck").checked = state.prefs.embed;
    $("dlModalRememberCheck").checked = false;
    updateModalElrcSelection();

    $("downloadModal").classList.add("open");
  }

  function updateModalElrcSelection() {
    $("dlChoiceElrc").classList.toggle("selected", state.pendingModalElrc);
    $("dlChoiceLrc").classList.toggle("selected", !state.pendingModalElrc);
  }

  function closeDownloadModal() {
    $("downloadModal").classList.remove("open");
    state.pendingDownloadTrack = null;
  }

  async function executeTrackDownload(track, quality, useElrc, embedLyrics) {
    const targetHash = pickHashForQuality(track, quality);
    if (!targetHash) {
      showToast("该曲目缺少有效 Hash，无法下载", "error");
      return;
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
        showToast(
          `已加入队列：${track.songname}（${useElrc ? "逐字 eLRC" : "逐句 LRC"}）`,
          "success"
        );
      } else {
        showToast(res.message || "下载任务创建失败", "error");
      }
    } catch (e) {
      showToast(`下载请求异常：${e.message}`, "error");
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
                <span class="tag tag-brass">${escapeHtml(t.quality)}</span>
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
  async function openForgeModal(track) {
    const quality = state.prefs.quality;
    const hash = pickHashForQuality(track, quality);
    showToast("正在解析网关直链...", "info", 1500);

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
        $("forgeSongLabel").textContent = `${track.singername} — ${track.songname} [${quality}]`;
        $("forgeDirectUrl").value = res.download_url || "未返回直链（可能需要登录或切换音质）";
        $("forgeGatewayUrl").value = res.gateway_url || "";
        $("openForgeDirectLink").href = res.download_url || "#";
        $("forgeModal").classList.add("open");
      } else {
        showToast(res.message || "直链解析失败", "error");
      }
    } catch (e) {
      showToast(`解析失败：${e.message}`, "error");
    }
  }

  // --------------------------------------------------------------------------
  // Audio Playback & Real-Time Word-by-Word Karaoke Lyrics
  // --------------------------------------------------------------------------
  async function playOnlineTrack(track) {
    if (!track) return;
    const tryQualities = ["128", "320", state.prefs.quality];
    let playUrl = "";
    let usedQuality = "128";

    showToast(`正在加载试听：${track.songname}`, "info", 1600);

    for (const q of tryQualities) {
      const hash = pickHashForQuality(track, q);
      if (!hash) continue;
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
          playUrl = res.download_url;
          usedQuality = q;
          break;
        }
      } catch (_) {}
    }

    if (!playUrl) {
      showToast("未获取到可试听直链，请检查登录状态或账号 VIP", "error");
      return;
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

  function playLocalAudio(asset) {
    const url = `/api/play_local?path=${encodeURIComponent(asset.audio_path)}`;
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

    const coverSrc = trackInfo.cover
      ? `/api/cover_proxy?url=${encodeURIComponent(trackInfo.cover)}`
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
            ? `<img class="playlist-thumb" src="/api/cover_proxy?url=${encodeURIComponent(pic)}" alt="" />`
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
    document.querySelectorAll(".playlist-card").forEach((el) => {
      el.classList.toggle("active", el.dataset.plId === String(listId));
    });

    $("playlistTracksBody").innerHTML = `<div class="empty-state"><p class="empty-state-title">正在读取歌单曲目...</p></div>`;
    $("batchDownloadPlaylistBtn").disabled = true;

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
      $("batchDownloadPlaylistBtn").disabled = state.playlistTracks.length === 0;
    } catch (e) {
      $("playlistTracksBody").innerHTML = `<div class="empty-state"><p class="empty-state-title">读取失败</p><p class="empty-state-sub">${escapeHtml(e.message)}</p></div>`;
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
      loadStudioCover(`/api/cover_proxy?url=${encodeURIComponent(track.cover)}`);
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

    if (!targetCanvas) {
      $("studioCanvasDimTag").textContent = `${baseW} × ${baseH} px`;
      $("studioTemplateTag").textContent = TEMPLATE_NAMES[s.template] || s.template;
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

    // Soft blurred cover atmosphere if cover is present
    if (s.coverImg) {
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

  function exportStudioPng(copyToClipboard = false) {
    const s = state.studio;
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

    // Search & Download preferences
    $("searchForm").addEventListener("submit", (e) => {
      e.preventDefault();
      performSearch(1);
    });
    $("prevPageBtn").addEventListener("click", () => performSearch(Math.max(1, state.searchPage - 1)));
    $("nextPageBtn").addEventListener("click", () => performSearch(state.searchPage + 1));

    $("globalQualitySelect").addEventListener("change", (e) => {
      state.prefs.quality = e.target.value;
      savePrefs();
    });
    $("globalEmbedLyricsCheck").addEventListener("change", (e) => {
      state.prefs.embed = e.target.checked;
      savePrefs();
    });
    $("askBeforeDownloadCheck").addEventListener("change", (e) => {
      state.prefs.askElrc = e.target.checked;
      savePrefs();
    });
    document.querySelectorAll("[data-lyric-fmt]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.prefs.elrc = btn.dataset.lyricFmt === "elrc";
        savePrefs();
      });
    });

    // Delegated actions on Search & Playlist ledgers
    ["searchResultsBody", "playlistTracksBody"].forEach((id) => {
      $(id).addEventListener("click", (e) => {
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
        playUrl: `/api/play_local?task_id=${encodeURIComponent(taskId)}`,
        isLocal: true,
      });
    });

    // Download Modal (eLRC prompt)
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
    $("confirmDownloadModalBtn").addEventListener("click", () => {
      const track = state.pendingDownloadTrack;
      if (!track) return;
      const quality = $("dlModalQualitySelect").value;
      const embed = $("dlModalEmbedCheck").checked;
      const useElrc = state.pendingModalElrc;
      const remember = $("dlModalRememberCheck").checked;

      state.prefs.quality = quality;
      state.prefs.elrc = useElrc;
      state.prefs.embed = embed;
      if (remember) state.prefs.askElrc = false;
      savePrefs();

      closeDownloadModal();
      executeTrackDownload(track, quality, useElrc, embed);
    });

    // Forge Modal
    $("closeForgeModalBtn").addEventListener("click", () => $("forgeModal").classList.remove("open"));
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
    $("batchDownloadPlaylistBtn").addEventListener("click", async () => {
      if (!state.playlistTracks.length) return;
      const useElrc = state.prefs.elrc;
      if (
        !confirm(
          `将按当前设置（${state.prefs.quality} / ${
            useElrc ? "逐字逐句 eLRC" : "普通逐句 LRC"
          }）批量下载本歌单共 ${state.playlistTracks.length} 首曲目，确认继续？`
        )
      ) {
        return;
      }
      for (const track of state.playlistTracks) {
        await executeTrackDownload(track, state.prefs.quality, useElrc, state.prefs.embed);
      }
      switchTab("search");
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
      renderLyricCard();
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
      renderLyricCard();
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
