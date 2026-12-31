// Put into each benchmark's page by bench.py: starts it and reports.
(function () {
  var RUN = "__RUN__", BENCH = "__BENCH__", began = Date.now();
  function post(kind, data) {
    try {
      var x = new XMLHttpRequest();
      x.open("POST", "/_b/post?run=" + RUN + "&kind=" + kind, true);
      x.setRequestHeader("Content-Type", "text/plain");
      x.send(JSON.stringify(data));
    } catch (e) {}
  }
  if (window.top !== window) return;
  window.__post = post;
  var errors = 0;
  window.addEventListener("error", function (e) {
    if (errors++ < 20) post("log", { error: String(e.message), at: String(e.filename).slice(-60) + ":" + e.lineno });
  });
  window.addEventListener("unhandledrejection", function (e) {
    if (errors++ < 20) post("log", { rejection: String(e.reason && (e.reason.stack || e.reason)).slice(0, 400) });
  });
  var said = 0, was = console.error;
  console.error = function (e) {
    if (said++ < 8) post("log", { console: [].map.call(arguments, function (a) { return String(a && (a.stack || a)); }).join(" ").slice(0, 500) });
    return was.apply(console, arguments);
  };
  function text(q) { var e = document.querySelector(q); return e ? e.textContent.trim() : ""; }
  function env() {
    return { ua: navigator.userAgent, w: innerWidth, h: innerHeight, dpr: devicePixelRatio, visible: document.visibilityState, focus: document.hasFocus && document.hasFocus() };
  }
  window.addEventListener("load", function () { post("load", env()); });
  function every(ms, f) { var t = setInterval(function () { try { if (f()) clearInterval(t); } catch (e) { clearInterval(t); post("error", String(e.stack || e)); } }, ms); }
  var last = "";
  function progress(p) { var s = JSON.stringify(p); if (s !== last) { last = s; post("progress", p); } }

  var benches = {
    probe: function () {
      window.addEventListener("load", function () {
        setTimeout(function () {
          var n = 0, t0 = performance.now();
          requestAnimationFrame(function f(t) {
            n++;
            if (performance.now() - t0 < 2000) requestAnimationFrame(f);
            else post("done", { fps: Math.round(n / (performance.now() - t0) * 1000), env: env() });
          });
          setTimeout(function () { if (!n) post("done", { fps: 0, env: env() }); }, 5000);
        }, 500);
      });
    },
    hello: function () { window.addEventListener("load", function () { requestAnimationFrame(function () { post("done", { t: Date.now() }); }); }); },
    speedometer: function () {
      every(1000, function () {
        var p = document.querySelector("#progress-completed");
        progress({ step: p && p.value, of: p && p.max, info: text("#info-label"), hash: location.hash });
        if (window.__failed) { post("error", window.__failed); return true; }
        var r = text("#result-number");
        if (r) {
          var m = window.__metrics || {}, out = {};
          for (var k in m) if (m[k] && typeof m[k].mean === "number") out[k] = { mean: m[k].mean, delta: m[k].delta, unit: m[k].unit };
          post(r === "Error" ? "error" : "done", { score: parseFloat(r), text: r, confidence: text("#confidence-number"), metrics: out });
          return true;
        }
      });
    },
    jetstream: function () {
      function states() {
        var out = {}, b = window.JetStream && window.JetStream.benchmarks;
        if (!b) return out;
        for (var i = 0; i < b.length; i++) {
          var s = b[i]._state, v = s;
          if (s === "DONE") { try { v = { score: b[i].score, sub: b[i].subScores() }; } catch (e) { v = "ERROR"; } }
          out[b[i].name] = v;
        }
        return out;
      }
      every(1000, function () {
        progress({ status: text("#status").slice(0, 80), tests: states() });
        var J = window.JetStream;
        if (J && J.isDone) {
          post("done", { tests: states(), text: text("#result-summary").slice(0, 200), errors: J.errors.map(function (e) { return (e.benchmark && e.benchmark.name || e.benchmark) + ": " + e.error; }).map(String) });
          return true;
        }
        if (/ERROR/.test(text("#status"))) { post("error", { status: text("#status"), tests: states() }); return true; }
      });
    },
    motionmark: function () {
      var started = false;
      every(1000, function () {
        var b = document.querySelector("#start-button");
        if (!started) {
          if (b && !b.disabled && window.benchmarkController) { started = true; post("progress", { fps: text("#frame-rate-label"), cls: document.body.className }); setTimeout(function () {
            var no = /without=([^&]+)/.exec(location.search);
            if (no) Suites[0].tests = Suites[0].tests.filter(function (t) { return decodeURIComponent(no[1]).split(",").indexOf(t.name) < 0; });
            var d = window.benchmarkController.benchmarkDefaultParameters, found = d["frame-rate"], want = /fps=(\d+)/.exec(location.search);
            if (want) d["frame-rate"] = d["system-frame-rate"] = +want[1];
            post("log", { found: found, used: d["frame-rate"] });
            window.benchmarkController.startBenchmark();
          }, 1500); }
          return false;
        }
        var res = document.querySelector("#results"), score = text("#results .score");
        if (res && /selected/.test(res.className) && score) {
          var names = [].map.call(document.querySelectorAll("#results-header tr"), function (e) { return e.textContent.trim(); });
          var vals = [].map.call(document.querySelectorAll("#results-score tr"), function (e) { return e.textContent.trim(); });
          post("done", { score: parseFloat(score), text: score, confidence: text("#results .confidence"), names: names, vals: vals, cls: document.body.className, env: env() });
          return true;
        }
      });
    },
    octane: function () {
      window.addEventListener("load", function () {
        var tests = {};
        post("progress", { tests: tests });
        setTimeout(function () {
          var skip = /skip=([\w,]+)/.exec(location.search), only = /only=([\w,]+)/.exec(location.search);
          skip = skip ? skip[1].split(",") : [];
          if (only) BenchmarkSuite.suites = BenchmarkSuite.suites.filter(function (s) { return only[1].split(",").indexOf(s.name) >= 0; });
          BenchmarkSuite.RunSuites({
            NotifyStart: function (n) { tests[n] = "RUNNING"; post("progress", { tests: tests }); },
            NotifyError: function (n, e) { tests[n] = "ERROR"; post("log", { bench: n, error: String(e && (e.stack || e)).slice(0, 400) }); },
            NotifyResult: function (n, r) { tests[n] = parseFloat(r); post("progress", { tests: tests }); },
            NotifyScore: function (s) { post("done", { score: parseFloat(s), tests: tests }); }
          }, skip);
        }, 1500);
      });
    },
    kraken: function () {
      document.addEventListener("DOMContentLoaded", function () {
        window.finish = function () {
          var sums = [], per = {};
          for (var i = 0; i < output.length; i++) { var s = 0; for (var k in output[i]) { s += output[i][k]; (per[k] = per[k] || []).push(output[i][k]); } sums.push(s); }
          post("done", { sums: sums, per: per });
        };
      });
      every(2000, function () { progress({ repeat: currentRepeat, test: tests[testIndex] }); return currentRepeat >= repeatCount; });
    },
    acid3: function () {
      var same = 0, was = "";
      every(1000, function () {
        var s = text("#score"); progress({ score: s });
        same = s === was ? same + 1 : 0; was = s;
        if (same >= 12 && /^\d+$/.test(s)) { post("done", { score: +s, of: 100 }); return true; }
      });
    },
    html5: function () {
      every(1000, function () {
        var s = text("#score strong"), m = /out of (\d+)/.exec(text("#score"));
        progress({ s: s });
        if (s) { post("done", { score: +s, of: m && +m[1] }); return true; }
      });
    }
  };
  if (benches[BENCH]) benches[BENCH]();
})();
