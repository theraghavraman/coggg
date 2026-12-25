// What a script test found out, for `coggg --web-tests`. Copied over the
// file of the same name in web-platform-tests, which is there for that.
(function () {
  const names = ["PASS", "FAIL", "TIMEOUT", "NOTRUN", "PRECONDITION_FAILED"];
  const said = new Map();
  const line = (t) => ({
    name: String(t.name),
    status: names[t.status] ?? "FAIL",
    message: t.message ? String(t.message).slice(0, 300) : undefined,
  });
  setup({ output: false });
  add_result_callback((t) => said.set(t.name, line(t)));
  add_completion_callback((tests, status) => {
    window.__cogggResult = JSON.stringify({
      status: ["OK", "ERROR", "TIMEOUT", "PRECONDITION_FAILED"][status.status],
      message: status.message ? String(status.message).slice(0, 300) : undefined,
      tests: tests.map(line),
    });
  });
  // When the time is up before the last test is done.
  window.__cogggSoFar = () => JSON.stringify({ status: "TIMEOUT", tests: [...said.values()] });
})();
