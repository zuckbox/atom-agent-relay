// 보기 페이지 시험(chromium) — XSS 표본이 글자로만 보이고, 토큰이 주소·저장소에 남지 않는다.
//   node tools/relay/test/view-page-test.cjs <git 모드 view 폴더> [스크린샷 경로]
// playwright가 없으면 건너뛴다(종료 코드 77).
"use strict";
const fs = require("fs"), http = require("http"), path = require("path");
let chromium;
try { ({ chromium } = require("playwright")); } catch (e) { console.log("playwright 없음 — 건너뜀"); process.exit(77); }
const dir = process.argv[2], shot = process.argv[3];
const VIEW = path.join(__dirname, "..", "view");
const PAYLOADS = ["<script>window.__xss=1</script>", "<img src=x onerror=\"window.__xss=2\">", "javascript:window.__xss=3", "<a href=\"javascript:window.__xss=4\">x</a>"];
let fails = 0;
const ok = (c, m) => { if (!c) { fails++; console.log("실패: " + m); } };

async function inspect(page, label) {
  await page.waitForFunction(() => window.__relayViewReady === true);
  const r = await page.evaluate(() => ({
    xss: window.__xss, imgs: document.querySelectorAll("img,iframe,object,embed,a,form,script[src^=javascript]").length,
    onattr: Array.from(document.querySelectorAll("*")).some((e) => Array.from(e.attributes).some((a) => /^on/i.test(a.name))),
    text: document.body.innerText, ls: window.localStorage.length, ss: window.sessionStorage.length, href: location.href,
  }));
  ok(r.xss === undefined, label + ": 스크립트가 실행됨 " + r.xss);
  ok(r.imgs === 0, label + ": 글자가 요소로 해석됨(" + r.imgs + ")");
  ok(!r.onattr, label + ": 이벤트 속성이 생김");
  PAYLOADS.forEach((p) => ok(r.text.includes(p), label + ": 글자로 보이지 않음 " + p));
  return r;
}

(async () => {
  const browser = await chromium.launch();
  // 1) 정적(git 모드) — file:// 로 연다
  {
    const page = await browser.newPage({ locale: "ko-KR", viewport: { width: 1100, height: 820 }, deviceScaleFactor: 1 });
    const dialogs = []; page.on("dialog", (d) => { dialogs.push(d.message()); d.dismiss(); });
    await page.goto("file://" + path.resolve(dir, "index.html"));
    await inspect(page, "정적");
    ok(dialogs.length === 0, "정적: 대화상자가 뜸");
    // 첨부 보기: 인용 표시와 본문(가림 유지)
    await page.getByRole("button", { name: /📎/ }).first().click();
    const t = await page.evaluate(() => document.querySelector(".panel").innerText);
    ok(/인용 데이터/.test(t), "첨부: 인용 표시");
    ok(!/hunter2/.test(t) && /\[가림\]/.test(t), "첨부: 가림 유지");
    await page.getByRole("button", { name: "닫기" }).click();
    // 탭·필터·언어
    for (const tab of ["대화", "주제", "토론방", "목록"]) await page.getByRole("button", { name: tab, exact: true }).click();
    await page.locator("#lang").click();
    ok((await page.evaluate(() => document.body.innerText)).includes("read-only"), "영어 전환");
    await page.locator("#lang").click();
    if (shot) await page.screenshot({ path: shot, fullPage: false });
    await page.close();
  }
  // 2) 서버 모드 — 같은 페이지 + 가짜 API(헤더 토큰 확인)
  {
    const lines = PAYLOADS.map((p, i) => ({ id: "A-main-20261129-000" + (i + 1), ts: 1795921200000 + i * 60000, fr: "A-main", to: ["C-main"], k: i === 0 ? "req" : "note", t: "X<b>1", s: p, ref: [], u: 0, qt: 0, st: i === 0 ? "open" : undefined, late: i === 0 }));
    const seen = [];
    const srv = http.createServer((req, res) => {
      seen.push({ url: req.url, auth: req.headers.authorization });
      const f = { "/relay/view": "index.html", "/relay/view/app.js": "app.js", "/relay/view/app.css": "app.css" }[req.url];
      if (f) { res.setHeader("content-type", f.endsWith(".js") ? "text/javascript" : f.endsWith(".css") ? "text/css" : "text/html"); let b = fs.readFileSync(path.join(VIEW, f), "utf8"); if (f === "index.html") b = b.replace("href=\"app.css\"", "href=\"/relay/view/app.css\"").replace("src=\"data.js\"", "src=\"/relay/view/data.js\"").replace("src=\"app.js\"", "src=\"/relay/view/app.js\""); return res.end(b); }
      if (req.url === "/relay/view/data.js") { res.setHeader("content-type", "text/javascript"); return res.end("window.RELAY_DATA = null;"); }
      if (req.url.startsWith("/relay/v1/view/lines")) {
        if (req.headers.authorization !== "Bearer tok_test_value") { res.statusCode = 401; return res.end("{}"); }
        res.setHeader("content-type", "application/json");
        return res.end(JSON.stringify({ now: 1795921200000 + 6 * 3600000, total: lines.length, more: false, lines: lines.slice().reverse(), hb: [{ fr: "A-main", ts: 1795921200000, quiet: true }] }));
      }
      res.statusCode = 404; res.end("{}");
    });
    await new Promise((r) => srv.listen(0, "127.0.0.1", r));
    const base = "http://127.0.0.1:" + srv.address().port;
    const page = await browser.newPage({ locale: "ko-KR" });
    page.on("dialog", (d) => { fails++; console.log("실패: 서버 모드 대화상자"); d.dismiss(); });
    await page.goto(base + "/relay/view");
    await page.waitForFunction(() => window.__relayViewReady === true);
    ok(await page.locator("input[type=password]").count() === 1, "서버: 토큰 입력칸(password)");
    await page.locator("input[type=password]").fill("tok_wrong"); await page.getByRole("button", { name: "열기" }).click();
    await page.waitForSelector(".err");
    ok(/토큰이 맞지 않습니다/.test(await page.locator(".err").innerText()), "서버: 401 안내");
    await page.locator("input[type=password]").fill("tok_test_value"); await page.getByRole("button", { name: "열기" }).click();
    await page.waitForSelector(".row");
    const r = await inspect(page, "서버");
    ok(r.ls === 0 && r.ss === 0, "서버: 브라우저 저장소에 아무것도 없다");
    ok(!r.href.includes("tok_"), "서버: 주소에 토큰 없음");
    ok(seen.every((s) => !s.url.includes("tok_")), "서버: 요청 주소에 토큰 없음");
    ok(seen.some((s) => s.auth === "Bearer tok_test_value"), "서버: 토큰은 헤더로");
    ok(/늦음/.test(r.text) && /감시 꺼짐/.test(r.text), "서버: 늦음·감시 꺼짐 표시");
    await page.close(); srv.close();
  }
  await browser.close();
  console.log(fails ? "페이지 시험 실패 " + fails : "페이지 시험 통과");
  process.exit(fails ? 1 : 0);
})().catch((e) => { console.log("오류: " + e.message); process.exit(1); });
