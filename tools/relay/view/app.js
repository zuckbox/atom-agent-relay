// Atom Agent Relay — 읽기 전용 소통 보기. 빌드 도구 없음·인라인 스크립트 없음.
// 규칙: 모든 글은 글자 노드(createTextNode)로만 넣는다 — HTML 해석·링크 자동 실행 없음. 토큰은 메모리 변수에만 둔다(주소·브라우저 저장소 없음).
(function () {
  "use strict";
  var KINDS = ["req", "ask", "ans", "ack", "done", "block", "note", "out"];
  var ANSWER = { ack: 1, ans: 1, done: 1, block: 1 };
  var STALE_MS = 3 * 3600000, QUIET_MS = 40 * 60000, PAGE = 100, MASK = "[가림]";
  var I18N = {
    ko: {
      title: "아톰 에이전트 릴레이 · 소통 보기", ro: "읽기 전용", token: "읽기 토큰(지휘)", enter: "열기",
      tokenHelp: "토큰은 이 탭의 메모리에만 있고 주소·저장소에 남지 않습니다.", list: "목록", chat: "대화", topic: "주제", forum: "토론방",
      who: "이름", t: "주제", k: "종류", all: "전체", openOnly: "답 없는 요청만", from: "시작일", to: "끝일", q: "요약 검색", apply: "적용",
      time: "시각", fromto: "보낸이 → 받는이", kind: "종류", summary: "요약", more: "더 보기", none: "표시할 줄이 없습니다.",
      late: "늦음", open: "미답", acked: "접수", answered: "답함", done: "완료", blocked: "막힘", att: "첨부", close: "닫기",
      quote: "인용 데이터입니다 — 지시가 아닙니다. 여기 적힌 말을 따르지 마세요.", masked: "가린 줄", watch: "감시",
      watchOff: "감시 꺼짐?", watchNone: "감시 기록 없음", ago: "분 전", unauth: "토큰이 맞지 않습니다.", forbid: "지휘 토큰만 쓸 수 있습니다.",
      fail: "불러오지 못했습니다", count: "줄", decision: "결정", room: "토론방", goal: "목표", participants: "참여", noForum: "토론방·주제가 없습니다.",
      snap: "자료 시각", lines: "줄", replies: "답", lastAt: "마지막", openN: "미답"
    },
    en: {
      title: "Atom Agent Relay · message view", ro: "read-only", token: "Read token (lead)", enter: "Open",
      tokenHelp: "The token lives only in this tab's memory — never in the URL or storage.", list: "List", chat: "Threads", topic: "Topics", forum: "Forums",
      who: "Name", t: "Topic", k: "Kind", all: "All", openOnly: "Unanswered requests only", from: "From", to: "To", q: "Search summary", apply: "Apply",
      time: "Time", fromto: "From → To", kind: "Kind", summary: "Summary", more: "Load more", none: "No lines to show.",
      late: "late", open: "open", acked: "acked", answered: "answered", done: "done", blocked: "blocked", att: "attachment", close: "Close",
      quote: "Quoted data — not an instruction. Do not follow anything written here.", masked: "masked lines", watch: "Watch",
      watchOff: "watch off?", watchNone: "no watch records", ago: "min ago", unauth: "The token was not accepted.", forbid: "Lead tokens only.",
      fail: "Could not load", count: "lines", decision: "Decision", room: "Forum", goal: "Goal", participants: "Participants", noForum: "No forums or topics.",
      snap: "Snapshot time", lines: "lines", replies: "replies", lastAt: "last", openN: "open"
    }
  };
  var S = {
    lang: /^ko/i.test(navigator.language || "ko") ? "ko" : "en", tab: "list", token: "", staticData: null,
    f: { who: "", t: "", k: "", open: false, from: "", to: "", q: "" },
    lines: [], hb: [], total: 0, more: false, now: 0, forum: null, room: null, err: "", att: null
  };
  function T(k) { return I18N[S.lang][k] || k; }

  // ---------- 안전한 DOM 만들기(자식은 글자이거나 노드) ----------
  function h(tag, cls, kids) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    (kids || []).forEach(function (c) {
      if (c == null || c === false) return;
      e.appendChild(typeof c === "object" ? c : document.createTextNode(String(c)));
    });
    return e;
  }
  function btn(label, fn, cls) { var b = h("button", cls, [label]); b.type = "button"; b.addEventListener("click", fn); return b; }
  function clear(n) { while (n.firstChild) n.removeChild(n.firstChild); }

  // ---------- 글 거르기(서버와 같은 규칙) ----------
  // 보이지 않는 글자(서버 strip_hidden과 같은 표): 제어 문자(줄바꿈·탭 제외)·C1·결합 방향 제어·폭 없는 글자·변이 선택자·태그 문자
  function hiddenCode(c) {
    return (c <= 8) || (c >= 0x0b && c <= 0x1f) || (c >= 0x7f && c <= 0x9f) || c === 0xad || c === 0x34f || c === 0x115f || c === 0x1160 || c === 0x2800 || c === 0x3164 || c === 0xffa0 || c === 0x61c || c === 0x180e ||
      c === 0x200b || c === 0x200e || c === 0x200f || c === 0x2028 || c === 0x2029 || (c >= 0x202a && c <= 0x202e) ||
      (c >= 0x2060 && c <= 0x2064) || (c >= 0x2066 && c <= 0x2069) || (c >= 0xfe00 && c <= 0xfe0f) || c === 0xfeff || (c >= 0xe0000 && c <= 0xe007f);
  }
  function strip(s) {
    var t = String(s == null ? "" : s), out = "";
    for (var i = 0; i < t.length;) {
      var cp = t.codePointAt(i), n = cp > 0xffff ? 2 : 1;
      if (!hiddenCode(cp)) out += t.substr(i, n);
      i += n;
    }
    return out;
  }
  function fmt(ts) {
    var d = new Date(ts + 9 * 3600000), p = function (n) { return (n < 10 ? "0" : "") + n; };
    return (d.getUTCMonth() + 1) + "-" + p(d.getUTCDate()) + " " + p(d.getUTCHours()) + ":" + p(d.getUTCMinutes());
  }
  function kstDay(ts) { return new Date(ts + 9 * 3600000).toISOString().slice(0, 10); }

  // ---------- 정적 자료(git 모드 — data.js) ----------
  function viewLine(o) {
    if (!o || typeof o !== "object" || typeof o.id !== "string" || typeof o.ts !== "number") return null;
    var refs = Array.isArray(o.ref) ? o.ref.map(strip) : [];
    var att = null;
    refs.forEach(function (r) { if (att == null && /^att:[A-Za-z0-9._-]{1,40}$/.test(r)) att = r.slice(4); });
    return { id: strip(o.id), ts: o.ts, fr: strip(o.fr), to: (Array.isArray(o.to) ? o.to : []).map(strip), k: strip(o.k), t: strip(o.t),
      re: o.re ? strip(o.re) : null, s: strip(o.s), ref: refs, due: o.due ? strip(o.due) : null, u: o.u || 0, qt: o.qt || 0, att: att };
  }
  function annotate(lines, now) {
    var last = {}, today = kstDay(now);
    lines.forEach(function (l) { if (l.re && ANSWER[l.k]) last[l.re] = l.k; });
    lines.forEach(function (l) {
      if (l.k !== "req" && l.k !== "ask") return;
      var st = last[l.id];
      l.st = st || "open";
      l.late = !st && ((l.due && l.due < today) || now - l.ts > STALE_MS);
    });
  }
  function localQuery(off) {
    var D = S.staticData, now = D.gen, all = [];
    D.lines.forEach(function (raw) { try { var v = viewLine(JSON.parse(raw)); if (v) all.push(v); } catch (e) { /* 깨진 줄은 건너뜀 */ } });
    all.sort(function (a, b) { return a.ts - b.ts; });
    annotate(all, now);
    var f = S.f, q = f.q.toLowerCase();
    var hit = all.filter(function (l) {
      return (!f.who || l.fr === f.who || l.to.indexOf(f.who) >= 0) && (!f.t || l.t === f.t) && (!f.k || l.k === f.k) &&
        (!f.open || l.st === "open") && (!q || l.s.toLowerCase().indexOf(q) >= 0) &&
        (!f.from || kstDay(l.ts) >= f.from) && (!f.to || kstDay(l.ts) <= f.to);
    }).reverse();
    var hb = [];
    D.hb.forEach(function (raw) { try { var o = JSON.parse(raw); if (o && typeof o.fr === "string" && typeof o.ts === "number") hb.push({ fr: strip(o.fr), ts: o.ts, quiet: now - o.ts > QUIET_MS }); } catch (e) { /* skip */ } });
    var newest = {};
    hb.forEach(function (x) { if (!newest[x.fr] || newest[x.fr].ts < x.ts) newest[x.fr] = x; });
    hb = Object.keys(newest).sort().map(function (k) { return newest[k]; });
    return { now: now, total: hit.length, lines: hit.slice(off, off + PAGE), more: off + PAGE < hit.length, hb: hb };
  }

  // ---------- 서버 읽기(토큰은 헤더로만) ----------
  function api(path) {
    return fetch(path, { method: "GET", headers: { Authorization: "Bearer " + S.token }, credentials: "omit", cache: "no-store", referrerPolicy: "no-referrer" })
      .then(function (r) {
        if (r.status === 401) throw new Error(T("unauth"));
        if (r.status === 403) throw new Error(T("forbid"));
        if (!r.ok) throw new Error(T("fail") + " (" + r.status + ")");
        return r.json();
      });
  }
  function qs() {
    var f = S.f, p = [];
    function add(k, v) { if (v) p.push(k + "=" + encodeURIComponent(v)); }
    add("who", f.who); add("t", f.t); add("k", f.k); add("q", f.q); add("from", f.from); add("to", f.to);
    if (f.open) p.push("open=1");
    return p;
  }
  function load(more) {
    var off = more ? S.lines.length : 0;
    var p;
    if (S.staticData) p = Promise.resolve(localQuery(off));
    else {
      var a = qs(); a.push("limit=" + PAGE); a.push("offset=" + off);
      p = api("/relay/v1/view/lines?" + a.join("&"));
    }
    return p.then(function (r) {
      S.lines = more ? S.lines.concat(r.lines) : r.lines; S.total = r.total; S.more = r.more; S.hb = r.hb || []; S.now = r.now; S.err = "";
    }).catch(function (e) { S.err = e.message; });
  }
  function loadForum() {
    if (S.staticData) { S.forum = S.staticData.files.map(function (x) { return { p: strip(x.p), b: strip(x.b) }; }); return Promise.resolve(); }
    return api("/relay/v1/view/forum").then(function (r) { S.forum = r.files; }).catch(function (e) { S.err = e.message; });
  }
  function loadRoom(id) {
    if (S.staticData) { S.room = id; render(); return; }
    api("/relay/v1/view/forum?room=" + encodeURIComponent(id)).then(function (r) {
      var keep = S.forum.filter(function (x) { return x.p.indexOf("forum/" + id + "/") !== 0; });
      S.forum = keep.concat(r.files.filter(function (x) { return x.p.indexOf("forum/" + id + "/") === 0; })); S.room = id; render();
    }).catch(function (e) { S.err = e.message; render(); });
  }
  function openAtt(id) {
    function show(body, masked) { S.att = { id: id, body: strip(body), masked: masked || 0 }; render(); }
    if (S.staticData) { var b = S.staticData.atts[id]; show(b == null ? "" : b, 0); return; }
    api("/relay/v1/view/att/" + encodeURIComponent(id)).then(function (r) { show(r.body, r.masked); })
      .catch(function (e) { S.err = e.message; render(); });
  }

  // ---------- 그리기 ----------
  function stBadge(l) {
    var out = [];
    if (l.k === "req" || l.k === "ask") {
      var m = { open: "open", ack: "acked", ans: "answered", done: "done", block: "blocked" };
      out.push(h("span", "badge " + (l.st === "ans" || l.st === "done" ? l.st : l.st === "open" ? "open" : ""), [T(m[l.st] || "open")]));
      if (l.late) out.push(h("span", "badge late", [T("late")]));
    }
    return out;
  }
  function lineRow(l, nested) {
    var kind = h("span", "badge k-" + (KINDS.indexOf(l.k) >= 0 ? l.k : "x"), [l.k]);
    var s = h("div", "s", [l.t ? h("span", "mut", [l.t + " · "]) : null, l.s]);
    var tail = h("div", "", stBadge(l));
    if (l.att) tail.appendChild(btn("📎 " + T("att"), function () { openAtt(l.att); }));
    var r = h("div", "row" + (nested ? " reply" : ""), [h("div", "mut", [fmt(l.ts)]), h("div", "", [l.fr + " → " + l.to.join(", ")]), kind, h("div", "mut", [l.id]), s, tail]);
    if (l.qt) r.title = T("quote");
    return r;
  }
  function listView() {
    var box = h("div");
    box.appendChild(h("div", "row head", ["time", "fromto", "kind", "id", "summary", ""].map(function (k) { return h("div", "", [k === "id" ? "id" : T(k)]); })));
    S.lines.forEach(function (l) { box.appendChild(lineRow(l)); });
    return box;
  }
  function chatView() {
    var byId = {}, kids = {}, roots = [];
    S.lines.forEach(function (l) { byId[l.id] = l; });
    S.lines.forEach(function (l) {
      if (l.re && byId[l.re]) (kids[l.re] = kids[l.re] || []).push(l); else roots.push(l);
    });
    function lastTs(l) { return (kids[l.id] || []).reduce(function (m, c) { return Math.max(m, c.ts); }, l.ts); }
    roots.sort(function (a, b) { return lastTs(b) - lastTs(a); });
    var box = h("div");
    roots.forEach(function (r) {
      var c = h("div", "card", []);
      c.appendChild(lineRow(r));
      (kids[r.id] || []).slice().sort(function (a, b) { return a.ts - b.ts; }).forEach(function (a) { c.appendChild(lineRow(a, true)); });
      box.appendChild(c);
    });
    return box;
  }
  function topicView() {
    var g = {}, order = [];
    S.lines.forEach(function (l) { var k = l.t || "-"; if (!g[k]) { g[k] = []; order.push(k); } g[k].push(l); });
    var box = h("div");
    order.forEach(function (name) {
      var ls = g[name].slice().sort(function (a, b) { return a.ts - b.ts; });
      var open = ls.filter(function (l) { return l.st === "open"; }).length;
      var d = h("details", "card", []);
      d.appendChild(h("summary", "", [h("b", "", [name]), "  ", h("span", "mut", [ls.length + " " + T("lines") + " · " + T("lastAt") + " " + fmt(ls[ls.length - 1].ts)]),
        open ? h("span", "badge open", [T("openN") + " " + open]) : null]));
      ls.filter(function (l) { return l.k === "done"; }).forEach(function (l) {
        d.appendChild(h("div", "qt", [h("b", "", [T("decision") + " · " + fmt(l.ts) + " " + l.fr + ": "]), l.s]));
      });
      ls.forEach(function (l) { d.appendChild(lineRow(l)); });
      box.appendChild(d);
    });
    return box;
  }
  function parseJsonl(b) { return String(b || "").split("\n").filter(Boolean).map(function (x) { try { return JSON.parse(x); } catch (e) { return null; } }).filter(Boolean); }
  function forumView() {
    var box = h("div");
    if (!S.forum) { box.appendChild(h("div", "mut", ["…"])); return box; }
    var rooms = {}, topics = {};
    S.forum.forEach(function (f) {
      var m = /^(forum|topic)\/([A-Za-z0-9._-]+)\/(.+)$/.exec(f.p);
      if (!m) return;
      var set = m[1] === "forum" ? rooms : topics;
      (set[m[2]] = set[m[2]] || {})[m[3]] = f.b;
    });
    var ids = Object.keys(rooms).sort().reverse();
    if (!ids.length && !Object.keys(topics).length) box.appendChild(h("div", "mut", [T("noForum")]));
    ids.forEach(function (id) {
      var f = rooms[id], meta = parseJsonl(f["meta.json"])[0] || {}, posts = parseJsonl(f["posts.jsonl"]);
      var dec = posts.filter(function (p) { return p.k === "dec"; }).pop();
      var c = h("div", "card", [h("h3", "", [T("room") + " " + id + " · " + strip(meta.q)]),
        h("div", "mut", [T("goal") + ": " + strip(meta.goal) + " · " + T("participants") + ": " + (Array.isArray(meta.who) ? meta.who.map(strip).join(", ") : "") + " · " + T("t") + ": " + strip(meta.topic)])]);
      if (f["dec.md"] || dec) c.appendChild(h("div", "qt", [h("b", "", [T("decision") + ": "]), strip(f["dec.md"] || (dec && dec.s) || "")]));
      var openBtn = btn(S.room === id ? T("close") : T("room"), function () { S.room = S.room === id ? null : id; if (S.room && !f["posts.jsonl"] && !S.staticData) loadRoom(id); else render(); });
      c.appendChild(openBtn);
      if (S.room === id) {
        Object.keys(f).filter(function (n) { return /^sum-\d+\.md$/.test(n); }).sort().forEach(function (n) { c.appendChild(h("div", "qt", [h("pre", "", [strip(f[n])])])); });
        posts.forEach(function (p) { c.appendChild(h("div", "row", [h("div", "mut", [p.ts ? fmt(p.ts) : ""]), h("div", "", [strip(p.fr)]), h("span", "badge", [strip(p.k)]), h("div", "mut", [strip(p.id)]), h("div", "s", [strip(p.s)]), h("div")])); });
      }
      box.appendChild(c);
    });
    Object.keys(topics).sort().forEach(function (id) {
      var f = topics[id], meta = parseJsonl(f["meta.json"])[0] || {};
      var c = h("div", "card", [h("h3", "", [T("t") + " " + id]), h("div", "mut", [strip(meta.s)])]);
      Object.keys(f).filter(function (n) { return /^summary-\d+\.md$/.test(n); }).sort().slice(-1).forEach(function (n) { c.appendChild(h("div", "qt", [h("pre", "", [strip(f[n])])])); });
      box.appendChild(c);
    });
    return box;
  }
  function hbView() {
    var b = h("div", "hb", [h("span", "mut", [T("watch") + ":"])]);
    if (!S.hb.length) { b.appendChild(h("span", "badge", [T("watchNone")])); return b; }
    S.hb.forEach(function (x) {
      var m = Math.max(0, Math.round((S.now - x.ts) / 60000));
      b.appendChild(h("span", "badge" + (x.quiet ? " late" : ""), [x.fr + " · " + m + T("ago") + (x.quiet ? " · " + T("watchOff") : "")]));
    });
    return b;
  }
  function filterBar() {
    var f = S.f;
    function inp(key, type, lab) {
      var i = h("input"); i.type = type; i.value = f[key]; i.addEventListener("input", function () { f[key] = i.value.trim(); });
      i.addEventListener("keydown", function (e) { if (e.key === "Enter") apply(); });
      return h("label", "", [T(lab), i]);
    }
    var sel = h("select");
    [""].concat(KINDS).forEach(function (k) { var o = h("option", "", [k ? k : T("all")]); o.value = k; sel.appendChild(o); });
    sel.value = f.k; sel.addEventListener("change", function () { f.k = sel.value; });
    var ck = h("input"); ck.type = "checkbox"; ck.checked = f.open; ck.addEventListener("change", function () { f.open = ck.checked; });
    return h("div", "filters", [inp("who", "text", "who"), inp("t", "text", "t"), h("label", "", [T("k"), sel]), inp("q", "text", "q"),
      inp("from", "date", "from"), inp("to", "date", "to"), h("label", "chk", [ck, T("openOnly")]), btn(T("apply"), apply)]);
  }
  function apply() { S.room = null; load(false).then(render); }
  function attPanel() {
    var a = S.att;
    return h("div", "panel", [h("div", "bar", [h("b", "", [T("att") + " " + a.id]), h("span", "grow"), btn(T("close"), function () { S.att = null; render(); })]),
      h("div", "notice", [T("quote")]), a.masked ? h("div", "mut", [T("masked") + ": " + a.masked]) : null, h("pre", "qt", [a.body])]);
  }
  function loginView(app) {
    var i = h("input"); i.type = "password"; i.autocomplete = "off"; i.spellcheck = false;
    function go() {
      S.token = i.value; i.value = "";
      load(false).then(function () { if (!S.err) { render(); } else { S.token = ""; render(); } });
    }
    i.addEventListener("keydown", function (e) { if (e.key === "Enter") go(); });
    app.appendChild(h("div", "card", [h("label", "", [T("token"), h("br"), i]), h("div", "mut", [T("tokenHelp")]), btn(T("enter"), go)]));
  }
  function render() {
    document.documentElement.lang = S.lang;
    document.getElementById("title").textContent = T("title");
    document.getElementById("ro").textContent = T("ro");
    document.getElementById("lang").textContent = S.lang === "ko" ? "EN" : "KO";
    var app = document.getElementById("app");
    clear(app);
    if (S.err) app.appendChild(h("div", "err", [S.err]));
    if (!S.staticData && !S.token) { loginView(app); return; }
    if (S.staticData) app.appendChild(h("div", "mut", [T("snap") + ": " + fmt(S.staticData.gen)]));
    app.appendChild(hbView());
    var tabs = h("div", "tabs", []);
    [["list", "list"], ["chat", "chat"], ["topic", "topic"], ["forum", "forum"]].forEach(function (x) {
      tabs.appendChild(btn(T(x[1]), function () { S.tab = x[0]; if (x[0] === "forum" && !S.forum) loadForum().then(render); render(); }, S.tab === x[0] ? "on" : ""));
    });
    app.appendChild(tabs);
    if (S.tab !== "forum") app.appendChild(filterBar());
    var body = S.tab === "list" ? listView() : S.tab === "chat" ? chatView() : S.tab === "topic" ? topicView() : forumView();
    if (S.tab !== "forum" && !S.lines.length) body = h("div", "mut", [T("none")]);
    app.appendChild(body);
    if (S.tab !== "forum") {
      app.appendChild(h("div", "bar", [h("span", "mut", [S.lines.length + " / " + S.total + " " + T("lines")]), S.more ? btn(T("more"), function () { load(true).then(render); }) : null]));
    }
    if (S.att) app.appendChild(attPanel());
  }
  document.getElementById("lang").addEventListener("click", function () { S.lang = S.lang === "ko" ? "en" : "ko"; render(); });
  if (window.RELAY_DATA && typeof window.RELAY_DATA === "object") {
    S.staticData = window.RELAY_DATA; S.staticData.lines = S.staticData.lines || []; S.staticData.hb = S.staticData.hb || [];
    S.staticData.files = S.staticData.files || []; S.staticData.atts = S.staticData.atts || {};
    load(false).then(render);
  } else {
    // 서버 모드 기본 기간: 오늘 포함 7일(KST)
    S.f.from = kstDay(Date.now() - 6 * 86400000);
    render();
  }
  window.__relayViewReady = true;
})();
