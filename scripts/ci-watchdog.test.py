"""Exercise cancellation decisions and the authenticated HTTP boundary without GitHub."""
import importlib.util
from contextlib import redirect_stderr, redirect_stdout
from functools import partial
import io
import json
import os
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from urllib.error import HTTPError, URLError

sys.dont_write_bytecode = True
path = Path(__file__).with_name("ci-watchdog.py")
spec = importlib.util.spec_from_file_location("ci_watchdog", path)
watchdog = importlib.util.module_from_spec(spec)
spec.loader.exec_module(watchdog)


SERVER_BARRIER = frozenset({"changes", "docs", "server-work-complete"})
DESKTOP_BARRIER = frozenset({"changes", "desktop-work-complete"})


def job(name, status="completed", conclusion="success", steps=None, runner_name="runner-1"):
    return {"id": 1, "name": name, "status": status, "conclusion": conclusion,
            "runner_name": runner_name, "steps": steps or []}


class Clock:
    def __init__(self):
        self.now = 0
        self.waits = []

    def sleep(self, seconds):
        self.waits.append(seconds)
        self.now += seconds


class Transport:
    def __init__(self, responses):
        self.responses = iter(responses)
        self.requests = []

    def __call__(self, request, timeout):
        self.requests.append((request, timeout))
        response = next(self.responses)
        if callable(response):
            response = response(request, timeout)
        if isinstance(response, Exception):
            raise response
        return io.BytesIO(json.dumps(response).encode())


class WatchdogTests(unittest.TestCase):
    def client(self, responses, clock=None):
        self.assertTrue(hasattr(watchdog, "GitHubRun"), "the run-scoped watchdog is missing")
        transport = Transport(responses)
        clock = clock or Clock()
        api = watchdog.GitHubRun("owner/repo", "123", "test-token", opener=transport,
                                 sleep=clock.sleep, monotonic=lambda: clock.now)
        api.completion_jobs = SERVER_BARRIER
        return api, transport, clock

    def watch(self, responses, limit=100):
        api, transport, clock = self.client(responses)
        result = watchdog.watch(api, sleep=clock.sleep, monotonic=lambda: clock.now,
                                max_seconds=limit)
        return result, transport, clock

    def test_completed_failure_cancels_only_its_own_run_immediately(self):
        result, transport, clock = self.watch([
            {"total_count": 2, "jobs": [job("docs", conclusion="failure"), job("go", "in_progress", None)]},
            {},
        ])
        self.assertEqual(result, "cancelled")
        self.assertEqual(clock.waits, [])
        request, timeout = transport.requests[-1]
        self.assertEqual(request.full_url, "https://api.github.com/repos/owner/repo/actions/runs/123/cancel")
        self.assertEqual(request.get_method(), "POST")
        self.assertEqual(request.get_header("Authorization"), "Bearer test-token")
        self.assertLessEqual(timeout, 10)

    def test_failed_step_gives_uploads_three_seconds_then_cancels(self):
        failed = job("desktop / build-mac-arm64", "in_progress", None,
                     [{"name": "voice", "status": "completed", "conclusion": "failure"},
                      {"name": "upload trace", "status": "in_progress", "conclusion": None}])
        result, transport, clock = self.watch([{"total_count": 1, "jobs": [failed]}, {}])
        self.assertEqual(result, "cancelled")
        self.assertEqual(clock.waits, [3])
        self.assertEqual(len(transport.requests), 2)

    def test_every_non_success_terminal_job_cancels_including_external_cancellation(self):
        for conclusion in ["failure", "timed_out", "startup_failure", "action_required", "cancelled", "stale"]:
            with self.subTest(conclusion=conclusion):
                result, transport, _ = self.watch([
                    {"total_count": 1, "jobs": [job("native", conclusion=conclusion)]},
                    {},
                ])
                self.assertEqual(result, "cancelled")
                self.assertEqual(transport.requests[-1][0].get_method(), "POST")

    def test_cancel_conflict_is_benign_only_after_confirming_completed_run(self):
        conflict = HTTPError("https://api.github.com", 409, "test-token", {}, io.BytesIO(b"test-token"))
        api, transport, _ = self.client([conflict, {"status": "completed", "conclusion": "cancelled"}])
        api.cancel()
        self.assertEqual([(r.get_method(), r.full_url) for r, _ in transport.requests], [
            ("POST", "https://api.github.com/repos/owner/repo/actions/runs/123/cancel"),
            ("GET", "https://api.github.com/repos/owner/repo/actions/runs/123"),
        ])

    def test_cancel_conflict_on_running_workflow_is_unconfirmed_failure(self):
        conflict = HTTPError("https://api.github.com", 409, "test-token", {}, io.BytesIO(b"test-token"))
        api, transport, _ = self.client([conflict, {"status": "in_progress", "conclusion": None}])
        with self.assertRaisesRegex(RuntimeError, "cancellation unconfirmed") as caught:
            api.cancel()
        self.assertNotIn("test-token", str(caught.exception))
        self.assertEqual(len(transport.requests), 2)

    def run_main(self, responses, *, event=None, env_changes=None, deadline=False):
        transport = Transport(responses)
        environment = {"GITHUB_REPOSITORY": "owner/repo", "GITHUB_RUN_ID": "123", "GH_TOKEN": "test-token",
                       "GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/main",
                       "CI_COMPLETION_JOBS": "changes docs server-work-complete"}
        environment.update(env_changes or {})
        environment = {key: value for key, value in environment.items() if value is not None}
        clock = Clock()
        original_watch = watchdog.watch
        with TemporaryDirectory(prefix="watchdog-test-", dir=path.parent) as directory:
            event_path = Path(directory) / "event.json"
            event_path.write_text(json.dumps(event or {}))
            environment["GITHUB_EVENT_PATH"] = str(event_path)
            stderr = io.StringIO()
            timer = partial(original_watch, sleep=clock.sleep, monotonic=lambda: clock.now,
                            max_seconds=10 if deadline else 100)
            with patch.dict(os.environ, environment, clear=True), \
                    patch.object(watchdog, "build_opener", return_value=SimpleNamespace(open=transport)), \
                    patch.object(watchdog, "GitHubRun", partial(watchdog.GitHubRun, sleep=clock.sleep, monotonic=lambda: clock.now)), \
                    patch.object(watchdog, "watch", timer), redirect_stderr(stderr):
                result = watchdog.main()
        return result, transport, stderr.getvalue()

    def test_terminal_jobs_api_error_fails_open_without_cancelling(self):
        error = HTTPError("https://api.github.com", 403, "test-token", {}, io.BytesIO(b"test-token"))
        result, transport, stderr = self.run_main([error])
        self.assertEqual(result, 0)
        self.assertEqual([r.get_method() for r, _ in transport.requests], ["GET"])
        self.assertIn("::warning::CI watchdog stopped watching", stderr)
        self.assertNotIn("test-token", stderr)

    def test_deadline_fails_open_without_cancelling(self):
        result, transport, stderr = self.run_main([
            {"total_count": 1, "jobs": [job("go", "in_progress", None)]},
            {"total_count": 1, "jobs": [job("go", "in_progress", None)]},
        ], deadline=True)
        self.assertEqual(result, 0)
        self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))
        self.assertIn("stopped watching", stderr)
        self.assertIn("deadline", stderr)

    def test_invalid_or_untrusted_environment_never_attempts_cancellation(self):
        for changes in [{"GITHUB_RUN_ID": "../456"}, {"GITHUB_EVENT_NAME": "pull_request"},
                        {"GH_TOKEN": ""}, {"GITHUB_REF": "refs/heads/feature"}]:
            with self.subTest(changes=changes):
                result, transport, _ = self.run_main([], env_changes=changes)
                self.assertEqual(result, 0)
                self.assertEqual(transport.requests, [])

    def test_startup_and_finished_roots_do_not_hide_later_matrix_children(self):
        roots = [job("changes"), job("docs")]
        result, transport, clock = self.watch([
            {"total_count": 0, "jobs": []},
            {"total_count": 2, "jobs": roots},
            {"total_count": 3, "jobs": roots + [job("desktop / client", "in_progress", None)]},
            {"total_count": 6, "jobs": roots + [job("desktop / client"), job("server-work-complete"),
              job("ci-watchdog", "in_progress", None), job("server-ok", "queued", None)]},
        ])
        self.assertEqual(result, "complete")
        self.assertEqual(clock.waits, [5, 5, 5])
        self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))

    def test_a_rerun_ignores_the_previous_attempts_records_until_its_own_jobs_report(self):
        # filter=latest returns a job's attempt-1 record until the rerun creates its attempt-2 job.
        roots = [job("changes"), job("docs"), job("server-work-complete")]
        stale = dict(job("desktop / voice", conclusion="cancelled"), run_attempt=1)
        api, transport, clock = self.client([
            {"total_count": 4, "jobs": roots + [stale]},
            {"total_count": 4, "jobs": roots + [dict(job("desktop / voice"), run_attempt=2)]},
        ])
        api.run_attempt = 2
        result = watchdog.watch(api, sleep=clock.sleep, monotonic=lambda: clock.now, max_seconds=100)
        self.assertEqual(result, "complete")
        self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))

    def test_a_rerun_still_cancels_on_its_own_attempts_failure(self):
        roots = [job("changes"), job("docs")]
        api, transport, clock = self.client([
            {"total_count": 3, "jobs": roots + [dict(job("go", conclusion="failure"), run_attempt=2)]},
            {},
        ])
        api.run_attempt = 2
        result = watchdog.watch(api, sleep=clock.sleep, monotonic=lambda: clock.now, max_seconds=100)
        self.assertEqual(result, "cancelled")

    def test_completion_requires_real_roots_and_all_real_jobs(self):
        roots = [job("changes"), job("docs")]
        result, transport, clock = self.watch([
            {"total_count": 1, "jobs": [job("server-work-complete")]},
            {"total_count": 4, "jobs": roots + [job("server-work-complete"), job("go", "queued", None)]},
            {"total_count": 4, "jobs": roots + [job("server-work-complete"), job("go", conclusion="skipped")]},
        ])
        self.assertEqual(result, "complete")
        self.assertEqual(clock.waits, [5, 5])
        self.assertEqual(len(transport.requests), 3)

    def test_failure_on_second_page_is_not_missed(self):
        first = [job("passing") for _ in range(50)]
        result, transport, _ = self.watch([
            {"total_count": 51, "jobs": first},
            {"total_count": 51, "jobs": [job("native", conclusion="timed_out")]}, {},
        ])
        self.assertEqual(result, "cancelled")
        self.assertEqual(transport.requests[0][0].full_url,
                         "https://api.github.com/repos/owner/repo/actions/runs/123/jobs?filter=latest&per_page=50&page=1")
        self.assertTrue(transport.requests[1][0].full_url.endswith("page=2"))

    def test_first_page_failure_cancels_before_any_second_page_read_or_recovery(self):
        for failed in [job("native", conclusion="failure"),
                       job("native", "in_progress", None, [{"status": "completed", "conclusion": "failure"}])]:
            with self.subTest(status=failed["status"]):
                first = [failed] + [job("passing") for _ in range(49)]
                next_reads = 0
                def second(request, _timeout):
                    nonlocal next_reads
                    if request.get_method() == "GET":
                        next_reads += 1
                        if next_reads <= 3:
                            return URLError("PRIVATE_SECOND_PAGE_OUTAGE")
                        return {"total_count": 51, "jobs": [job("passing")]}
                    return {}
                result, transport, clock = self.watch([
                    {"total_count": 51, "jobs": first}, second, second, second, second, second])
                self.assertEqual(result, "cancelled")
                self.assertEqual(clock.waits, [] if failed["status"] == "completed" else [3])
                self.assertEqual(len(transport.requests), 2)
                self.assertEqual(transport.requests[-1][0].get_method(), "POST")

    def test_first_page_completed_roots_and_ignored_failure_cannot_hide_second_page_work(self):
        first = [job("changes"), job("docs"), job("server-work-complete"), job("ci-watchdog", conclusion="failure")]
        first += [job("passing") for _ in range(46)]
        result, transport, clock = self.watch([
            {"total_count": 51, "jobs": first},
            {"total_count": 51, "jobs": [job("native", "in_progress", None)]},
            {"total_count": 51, "jobs": first},
            {"total_count": 51, "jobs": [job("native")]},
        ])
        self.assertEqual(result, "complete")
        self.assertEqual(clock.waits, [5])
        self.assertEqual(len(transport.requests), 4)
        self.assertEqual([r.full_url.rsplit("=", 1)[1] for r, _ in transport.requests], ["1", "2", "1", "2"])

    def test_a_jobs_page_that_fails_is_asked_for_again_smaller(self):
        error = HTTPError("https://api.github.com", 502, "bad gateway", {}, io.BytesIO(b""))
        jobs = [job("passing") for _ in range(65)]
        api, transport, _ = self.client([
            {"total_count": 65, "jobs": jobs[:50]}, error,
            {"total_count": 65, "jobs": jobs[50:60]}, {"total_count": 65, "jobs": jobs[60:]}])
        self.assertEqual(len(api.jobs()), 65)
        self.assertEqual([r.full_url.split("per_page=")[1] for r, _ in transport.requests],
                         ["50&page=1", "50&page=2", "10&page=6", "10&page=7"])

    def test_a_server_run_of_33_jobs_is_one_look(self):
        api, transport, _ = self.client([{"total_count": 33, "jobs": [job("passing") for _ in range(33)]}])
        self.assertEqual(len(api.jobs()), 33)
        self.assertEqual(len(transport.requests), 1)

    def test_incomplete_page_cannot_look_like_finished_ci(self):
        api, _, _ = self.client([{"total_count": 2, "jobs": []}])
        with self.assertRaisesRegex(RuntimeError, "incomplete jobs page"):
            api.jobs()

    def test_redirect_refuses_to_forward_the_token(self):
        request = watchdog.Request("https://api.github.com/repos/owner/repo/actions/runs/123/jobs",
                                   headers={"Authorization": "Bearer test-token"})
        with self.assertRaises(HTTPError) as caught:
            watchdog.NoRedirect().redirect_request(request, io.BytesIO(b""), 302,
                                                   "redirect", {}, "https://evil.invalid/steal")
        caught.exception.close()

    def test_transient_http_and_network_errors_have_bounded_retries(self):
        error = HTTPError("https://api.github.com", 503, "unavailable", {}, io.BytesIO(b"secret"))
        api, transport, clock = self.client([error, URLError("offline"), {"total_count": 0, "jobs": []}])
        self.assertEqual(api.jobs(), [])
        self.assertEqual(clock.waits, [1, 2])
        self.assertEqual(len(transport.requests), 3)
        api, transport, _ = self.client([URLError("offline")] * 3)
        with self.assertRaisesRegex(RuntimeError, "unavailable after 3 attempts"):
            api.request("/jobs?filter=latest&per_page=100&page=1")
        self.assertEqual(len(transport.requests), 3)

    def test_jobs_recovers_after_three_transient_failures_then_cancels_observed_failure_without_delay(self):
        for failure in [URLError("PRIVATE_NETWORK_SECRET"), TimeoutError("PRIVATE_TIMEOUT_SECRET"),
                        HTTPError("https://api.github.com", 503, "PRIVATE_HTTP_SECRET", {}, io.BytesIO(b"PRIVATE_BODY_SECRET"))]:
            with self.subTest(failure=type(failure).__name__):
                output = io.StringIO()
                with redirect_stdout(output):
                    result, transport, clock = self.watch([failure] * 3 + [
                        {"total_count": 1, "jobs": [job("native", conclusion="failure")]}, {}])
                self.assertEqual(result, "cancelled")
                self.assertEqual(clock.waits, [1, 2, 5])
                self.assertEqual(len(transport.requests), 5)
                self.assertEqual(transport.requests[-1][0].get_method(), "POST")
                self.assertNotIn("PRIVATE_", output.getvalue())

    def test_job_read_outage_budget_includes_request_time_and_caps_remaining_timeout(self):
        clock = Clock()
        requests = []
        def offline(request, timeout):
            requests.append((request, timeout))
            clock.now += timeout
            raise TimeoutError("PRIVATE_TIMEOUT_SECRET")
        api = watchdog.GitHubRun("owner/repo", "123", "test-token", opener=offline,
                                 sleep=clock.sleep, monotonic=lambda: clock.now)
        with self.assertRaisesRegex(RuntimeError, "recovery budget.*timeout") as caught:
            api.jobs()
        self.assertLessEqual(clock.now, watchdog.JOBS_READ_BUDGET)
        self.assertGreater(clock.now, watchdog.JOBS_READ_BUDGET - watchdog.JOBS_REQUEST_TIMEOUT)
        self.assertTrue(all(0 < timeout <= watchdog.JOBS_REQUEST_TIMEOUT for _, timeout in requests))
        self.assertNotIn("PRIVATE_", str(caught.exception))

    def test_a_jobs_read_cut_off_mid_body_is_retried(self):
        # Main run 41917570494: GitHub cut a jobs response off; IncompleteRead crashed the watcher, which cancelled the run.
        from http.client import IncompleteRead
        clock = Clock()
        calls = []
        class CutOff:
            def __enter__(self):
                return self
            def __exit__(self, *_):
                return False
            def read(self):
                raise IncompleteRead(b'{"total_count": 1, "jo')
        def opener(request, timeout):
            calls.append(request)
            if len(calls) == 1:
                return CutOff()
            return io.BytesIO(json.dumps({"total_count": 0, "jobs": []}).encode())
        api = watchdog.GitHubRun("owner/repo", "123", "test-token", opener=opener,
                                 sleep=clock.sleep, monotonic=lambda: clock.now)
        self.assertEqual(api.jobs(), [])
        self.assertEqual(len(calls), 2)

    def test_a_jobs_read_slower_than_eight_seconds_still_succeeds(self):
        # PR #149's main run: GitHub answered the jobs read in ~9 s every time; an 8 s socket timeout cancelled the run.
        clock = Clock()
        def slow(request, timeout):
            if timeout < 9:
                clock.now += timeout
                raise TimeoutError("PRIVATE_TIMEOUT_SECRET")
            clock.now += 9
            return io.BytesIO(json.dumps({"total_count": 0, "jobs": []}).encode())
        api = watchdog.GitHubRun("owner/repo", "123", "test-token", opener=slow,
                                 sleep=clock.sleep, monotonic=lambda: clock.now)
        self.assertEqual(api.jobs(), [])
        self.assertEqual(clock.now, 9)

    def test_own_api_failure_fails_open(self):
        def read_outage(request, _timeout):
            return URLError("PRIVATE_SECRET") if request.get_method() == "GET" else {}
        result, transport, stderr = self.run_main([read_outage] * 100)
        self.assertEqual(result, 0)
        self.assertIn("::warning::CI watchdog stopped watching", stderr)
        self.assertIn("recovery budget", stderr)
        self.assertNotIn("PRIVATE_SECRET", stderr)
        self.assertNotIn("test-token", stderr)
        self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))
        self.assertLess(len(transport.requests), 100)

    def test_a_job_that_never_got_a_runner_is_not_a_failure(self):
        # Seen on macOS jobs that queued ~15 min without a runner: completed, cancelled, no runner, no steps.
        never = job("native / mac", conclusion="cancelled", runner_name="")
        running = job("go", "in_progress", None)
        api, transport, clock = self.client([
            {"total_count": 2, "jobs": [never, running]},
            {"total_count": 2, "jobs": [dict(never, runner_name=None), job("go")]},
            {"total_count": 5, "jobs": [job("changes"), job("docs"), job("server-work-complete"),
                                        dict(never, runner_name=None), job("go")]},
        ])
        result = watchdog.watch(api, sleep=clock.sleep, monotonic=lambda: clock.now, max_seconds=100)
        self.assertEqual(result, "complete")
        self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))

    def test_a_build_failure_still_cancels(self):
        result, transport, _ = self.watch([
            {"total_count": 2, "jobs": [job("go-api-1", conclusion="failure"), job("go", "in_progress", None)]},
            {},
        ])
        self.assertEqual(result, "cancelled")
        self.assertEqual(transport.requests[-1][0].get_method(), "POST")

    def test_retry_after_is_respected_without_exceeding_read_budget(self):
        for seconds in [12, 3600]:
            error = HTTPError("https://api.github.com", 429, "PRIVATE_SECRET", {"Retry-After": str(seconds)}, io.BytesIO())
            api, transport, clock = self.client([error, {"total_count": 0, "jobs": []}])
            if seconds < watchdog.JOBS_READ_BUDGET:
                self.assertEqual(api.jobs(), [])
                self.assertEqual(clock.waits, [12])
                self.assertEqual(len(transport.requests), 2)
            else:
                with self.assertRaisesRegex(RuntimeError, "recovery budget.*HTTP 429"):
                    api.jobs()
                self.assertEqual(clock.now, watchdog.JOBS_READ_BUDGET)
                self.assertEqual(len(transport.requests), 1)

    def test_definitive_auth_and_malformed_responses_do_not_enter_read_recovery(self):
        for code in [401, 403, 404]:
            error = HTTPError("https://api.github.com", code, "PRIVATE_SECRET", {}, io.BytesIO(b"PRIVATE_SECRET"))
            api, transport, clock = self.client([error])
            with self.assertRaisesRegex(RuntimeError, f"HTTP {code}"):
                api.jobs()
            self.assertEqual(clock.waits, [])
            self.assertEqual(len(transport.requests), 1)
        clock = Clock()
        calls = []
        def malformed(request, timeout):
            calls.append(request)
            return io.BytesIO(b'PRIVATE_SECRET not JSON')
        api = watchdog.GitHubRun("owner/repo", "123", "test-token", opener=malformed,
                                 sleep=clock.sleep, monotonic=lambda: clock.now)
        with self.assertRaisesRegex(RuntimeError, "malformed JSON") as caught:
            api.jobs()
        self.assertEqual(clock.waits, [])
        self.assertEqual(len(calls), 1)
        self.assertNotIn("PRIVATE_SECRET", str(caught.exception))
        api, transport, clock = self.client([{"total_count": 1, "jobs": "PRIVATE_SECRET"}])
        with self.assertRaisesRegex(RuntimeError, "malformed jobs response"):
            api.jobs()
        self.assertEqual(clock.waits, [])
        self.assertEqual(len(transport.requests), 1)

    def test_permission_error_fails_without_retry_or_disclosing_token(self):
        error = HTTPError("https://api.github.com", 403, "test-token", {}, io.BytesIO(b"test-token"))
        api, transport, clock = self.client([error])
        with self.assertRaisesRegex(RuntimeError, "GitHub API returned HTTP 403") as caught:
            api.jobs()
        self.assertNotIn("test-token", str(caught.exception))
        self.assertEqual(clock.waits, [])
        self.assertEqual(len(transport.requests), 1)

    def test_hard_deadline_cannot_poll_forever(self):
        api, transport, clock = self.client([{"total_count": 0, "jobs": []}] * 2)
        with self.assertRaisesRegex(RuntimeError, "deadline"):
            watchdog.watch(api, sleep=clock.sleep, monotonic=lambda: clock.now, max_seconds=10)
        self.assertEqual(clock.now, 10)
        self.assertEqual(len(transport.requests), 2)

    def test_untrusted_events_and_arbitrary_run_paths_are_rejected_before_http(self):
        self.assertTrue(hasattr(watchdog, "GitHubRun"), "the run-scoped watchdog is missing")
        for repo, run in [("owner/repo/other", "123"), ("owner/repo", "../456"),
                          ("https://evil.invalid", "123"), ("owner/repo", "0")]:
            with self.assertRaises(ValueError):
                watchdog.GitHubRun(repo, run, "token")
        base = {"GITHUB_REPOSITORY": "owner/repo", "GITHUB_RUN_ID": "123", "GH_TOKEN": "token",
                "GITHUB_EVENT_NAME": "pull_request", "GITHUB_REF": "refs/pull/1/merge",
                "CI_COMPLETION_JOBS": "changes desktop-work-complete"}
        trusted = {"pull_request": {"head": {"repo": {"full_name": "owner/repo"}}}}
        self.assertIsInstance(watchdog.from_environment(base, trusted), watchdog.GitHubRun)
        for event, changes in [({"pull_request": {"head": {"repo": {"full_name": "fork/repo"}}}}, {}),
                               ({}, {}), ({}, {"GITHUB_EVENT_NAME": "workflow_dispatch"}),
                               ({}, {"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/feature"})]:
            with self.assertRaises(ValueError):
                watchdog.from_environment(base | changes, event)
        self.assertIsInstance(watchdog.from_environment(base | {"GITHUB_EVENT_NAME": "push",
                              "GITHUB_REF": "refs/heads/main"}, {}), watchdog.GitHubRun)
        # The nightly run: GitHub starts it on the default branch, and only there is it trusted.
        self.assertIsInstance(watchdog.from_environment(base | {"GITHUB_EVENT_NAME": "schedule",
                              "GITHUB_REF": "refs/heads/main"}, {}), watchdog.GitHubRun)
        with self.assertRaises(ValueError):
            watchdog.from_environment(base | {"GITHUB_EVENT_NAME": "schedule", "GITHUB_REF": "refs/heads/feature"}, {})


    def test_the_completion_barrier_comes_from_the_workflow_step_env(self):
        base = {"GITHUB_REPOSITORY": "owner/repo", "GITHUB_RUN_ID": "123", "GH_TOKEN": "token",
                "GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/main"}
        for value, barrier in [("changes docs server-work-complete", SERVER_BARRIER),
                               ("changes desktop-work-complete", DESKTOP_BARRIER),
                               ("  changes   desktop-work-complete ", DESKTOP_BARRIER)]:
            with self.subTest(value=value):
                api = watchdog.from_environment(base | {"CI_COMPLETION_JOBS": value}, {})
                self.assertEqual(api.completion_jobs, barrier)

    def test_a_missing_or_malformed_completion_barrier_fails_open_before_any_request(self):
        # Without its own workflow's barrier the watcher could call a run complete too early, or never.
        for value in [None, "", "docs server-work-complete", "changes", "changes docs",
                      "changes server-work-complete;rm", "changes ci-watchdog server-work-complete",
                      "changes server-ok server-work-complete", "changes server-work-complete desktop-work-complete"]:
            with self.subTest(value=value):
                result, transport, stderr = self.run_main([], env_changes={"CI_COMPLETION_JOBS": value})
                self.assertEqual(result, 0)
                self.assertEqual(transport.requests, [])
                self.assertIn("::warning::CI watchdog stopped watching", stderr)
                self.assertIn("CI_COMPLETION_JOBS", stderr)

    def test_the_desktop_barrier_completes_without_a_docs_job(self):
        api, transport, clock = self.client([
            {"total_count": 4, "jobs": [job("changes"), job("desktop / client", "in_progress", None),
                                        job("ci-watchdog", "in_progress", None), job("desktop-gpui-ok", "queued", None)]},
            {"total_count": 5, "jobs": [job("changes"), job("desktop / client"), job("desktop-work-complete"),
                                        job("ci-watchdog", "in_progress", None), job("desktop-gpui-ok", "queued", None)]},
        ])
        api.completion_jobs = DESKTOP_BARRIER
        result = watchdog.watch(api, sleep=clock.sleep, monotonic=lambda: clock.now, max_seconds=100)
        self.assertEqual(result, "complete")
        self.assertEqual(clock.waits, [5])
        self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))

    def test_the_server_barrier_waits_for_docs(self):
        result, transport, clock = self.watch([
            {"total_count": 2, "jobs": [job("changes"), job("server-work-complete")]},
            {"total_count": 3, "jobs": [job("changes"), job("server-work-complete"), job("docs", "in_progress", None)]},
            {"total_count": 3, "jobs": [job("changes"), job("server-work-complete"), job("docs")]},
        ])
        self.assertEqual(result, "complete")
        self.assertEqual(clock.waits, [5, 5])

    def test_the_aggregate_checks_are_never_watched(self):
        # Each *-ok job needs the watcher, so its result is never the watcher's business.
        for aggregate in ["server-ok", "desktop-gpui-ok"]:
            with self.subTest(aggregate=aggregate):
                result, transport, _ = self.watch([
                    {"total_count": 4, "jobs": [job("changes"), job("docs"), job("server-work-complete"),
                                                job(aggregate, conclusion="failure")]},
                ])
                self.assertEqual(result, "complete")
                self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))


def unplaced(name):
    # A hosted job GitHub never placed (desktop sign run 51763116945's build-mac): cancelled, no runner, no steps.
    return job(name, conclusion="cancelled", runner_name=None)


def waiting(name):
    return job(name, "queued", None, runner_name=None)


def running(name):
    return job(name, "in_progress", None)


class SignWatchdogTests(unittest.TestCase):
    """The `sign-watch` and `sign-cancel` modes: desktop-sign.yml's starved-watchdog job."""

    ENVIRONMENT = {"GITHUB_REPOSITORY": "owner/repo", "GITHUB_RUN_ID": "123", "GH_TOKEN": "test-token", "GITHUB_RUN_ATTEMPT": "1",
                   "GITHUB_WORKFLOW_REF": "owner/repo/.github/workflows/desktop-sign.yml@refs/heads/main"}

    def page(self, *jobs):
        jobs = [job("gate"), *jobs, running("starved-watchdog")]
        return {"total_count": len(jobs), "jobs": jobs}

    def main(self, mode, responses, env_changes=None):
        """Runs one mode as its step does. Returns its exit code, what it wrote to GITHUB_OUTPUT, the transport, the clock and its text."""
        transport, clock, text = Transport(responses), Clock(), io.StringIO()
        with TemporaryDirectory(prefix="watchdog-test-", dir=path.parent) as directory:
            output = Path(directory) / "output"
            output.touch()
            environment = self.ENVIRONMENT | {"GITHUB_OUTPUT": str(output)} | (env_changes or {})
            timer = partial(watchdog.watch_sign_builds, sleep=clock.sleep, monotonic=lambda: clock.now)
            with patch.dict(os.environ, environment, clear=True), \
                    patch.object(watchdog, "build_opener", return_value=SimpleNamespace(open=transport)), \
                    patch.object(watchdog, "GitHubRun", partial(watchdog.GitHubRun, sleep=clock.sleep, monotonic=lambda: clock.now)), \
                    patch.object(watchdog, "watch_sign_builds", timer), redirect_stderr(text), redirect_stdout(text):
                result = watchdog.main([mode])
            return result, output.read_text(), transport, clock, text.getvalue()

    def test_the_decision_for_each_state_of_the_two_builds(self):
        mac, win = "build-mac", "build-win"
        failed_step = job(win, "in_progress", None, [{"name": "x", "status": "completed", "conclusion": "failure"}])
        for expected, builds in [
            ("placed", [running(mac), running(win)]),
            ("placed", [job(mac), running(win)]),
            ("placed", [job(mac), job(win)]),
            ("starved", [unplaced(mac), running(win)]),
            ("starved", [unplaced(mac), job(win)]),
            ("starved", [running(mac), unplaced(win)]),
            ("starved", [unplaced(mac), waiting(win)]),
            ("starved", [unplaced(mac), unplaced(win)]),
            ("failed", [job(mac, conclusion="failure"), running(win)]),
            ("failed", [unplaced(mac), job(win, conclusion="failure")]),
            ("failed", [unplaced(mac), job(win, conclusion="timed_out")]),
            ("failed", [unplaced(mac), job(win, conclusion="cancelled")]),
            ("failed", [unplaced(mac), failed_step]),
            ("waiting", [waiting(mac), running(win)]),
            ("waiting", [waiting(mac), waiting(win)]),
            ("waiting", [running(mac)]),
            ("waiting", []),
        ]:
            with self.subTest(expected=expected, builds=[(b["name"], b["status"], b["conclusion"]) for b in builds]):
                self.assertEqual(watchdog.sign_builds_state([job("gate"), *builds]), expected)
        # Only the two builds count: an unplaced job of another name is not this watchdog's business.
        self.assertEqual(watchdog.sign_builds_state([running(mac), running(win), unplaced("other")]), "placed")

    def test_both_builds_placed_ends_the_watch_without_a_marker_or_a_cancel(self):
        result, output, transport, clock, _ = self.main("sign-watch", [
            self.page(waiting("build-mac"), waiting("build-win")),
            self.page(waiting("build-mac"), running("build-win")),
            self.page(running("build-mac"), running("build-win")),
        ])
        self.assertEqual((result, output, clock.waits), (0, "", [30, 30]))
        self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))

    def test_a_build_that_never_got_a_runner_sets_the_output_after_a_second_look_and_cancels_nothing_itself(self):
        starved = self.page(unplaced("build-mac"), running("build-win"))
        result, output, transport, clock, text = self.main("sign-watch", [starved, starved])
        self.assertEqual((result, output, clock.waits), (0, "starved=true\n", [20]))
        self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))
        # Job ids and conclusions only.
        self.assertNotIn("build-", text)
        self.assertNotIn("test-token", text)

    def test_a_person_cancelling_the_run_is_not_taken_for_a_starved_build(self):
        # Their cancel also leaves queued builds cancelled with no runner. It stops this job within seconds, long
        # before the second look, so the marker step never runs.
        def interrupted(request, timeout):
            raise KeyboardInterrupt

        with self.assertRaises(KeyboardInterrupt):
            self.main("sign-watch", [self.page(unplaced("build-mac"), unplaced("build-win")), interrupted])

    def test_a_real_failure_ends_the_watch_without_a_cancel(self):
        result, output, transport, _, _ = self.main("sign-watch", [self.page(unplaced("build-mac"), job("build-win", conclusion="failure"))])
        self.assertEqual((result, output, len(transport.requests)), (0, "", 1))

    def test_a_failure_seen_on_the_second_look_wins(self):
        result, output, _, _, _ = self.main("sign-watch", [
            self.page(unplaced("build-mac"), running("build-win")),
            self.page(unplaced("build-mac"), job("build-win", conclusion="failure")),
        ])
        self.assertEqual((result, output), (0, ""))

    def test_reads_that_fail_for_five_minutes_end_the_watch_without_a_cancel(self):
        def refused(request, timeout):
            raise HTTPError(request.full_url, 403, "test-token", {}, io.BytesIO(b"test-token"))

        for outage in [refused, URLError("down")]:
            with self.subTest(outage=outage):
                result, output, transport, clock, text = self.main("sign-watch", [self.page(waiting("build-mac"), running("build-win"))] + [outage] * 200)
                self.assertEqual((result, output), (0, ""))
                self.assertGreaterEqual(clock.now, 300)
                self.assertLessEqual(clock.now, 300 + 60)
                self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))
                self.assertIn("::warning::", text)
                self.assertNotIn("test-token", text)

    def test_a_short_outage_does_not_end_the_watch(self):
        starved = self.page(unplaced("build-mac"), running("build-win"))
        error = HTTPError("https://api.github.com", 403, "x", {}, io.BytesIO(b""))
        result, output, _, _, _ = self.main("sign-watch", [self.page(waiting("build-mac"), running("build-win")), error, {"jobs": "?"}, starved, error, starved])
        self.assertEqual((result, output), (0, "starved=true\n"))

    def test_a_build_still_queued_at_the_deadline_is_left_alone(self):
        # The watch ends itself, green, before the job's 25 minutes: a job that times out would turn the run red.
        result, output, transport, clock, text = self.main("sign-watch", [self.page(waiting("build-mac"), running("build-win"))] * 100)
        self.assertEqual((result, output), (0, ""))
        self.assertEqual(clock.now, watchdog.SIGN_WATCH_SECONDS)
        self.assertGreater(watchdog.SIGN_WATCH_SECONDS, 20 * 60)
        self.assertLessEqual(watchdog.SIGN_WATCH_SECONDS, 23 * 60)
        self.assertTrue(all(r.get_method() == "GET" for r, _ in transport.requests))
        self.assertIn("::warning::", text)

    def test_the_cancel_mode_cancels_its_own_run_only(self):
        result, output, transport, _, _ = self.main("sign-cancel", [{}])
        self.assertEqual((result, output), (0, ""))
        self.assertEqual([(r.get_method(), r.full_url) for r, _ in transport.requests],
                         [("POST", "https://api.github.com/repos/owner/repo/actions/runs/123/cancel")])

    def test_a_refused_cancel_fails_its_step_so_the_marker_no_longer_counts(self):
        # The run goes on, so the marker must not speak for a later cancel, a person's. The job may fail (continue-on-error).
        error = HTTPError("https://api.github.com", 403, "test-token", {}, io.BytesIO(b"test-token"))
        result, _, _, _, text = self.main("sign-cancel", [error])
        self.assertEqual(result, 1)
        self.assertIn("::warning::", text)
        self.assertNotIn("test-token", text)

    def test_only_mains_sign_workflow_on_its_first_attempt_is_watched_or_cancelled(self):
        for changes in [{"GITHUB_WORKFLOW_REF": "owner/repo/.github/workflows/server.yml@refs/heads/main"},
                        {"GITHUB_WORKFLOW_REF": "owner/repo/.github/workflows/desktop-sign.yml@refs/heads/feature"},
                        {"GITHUB_WORKFLOW_REF": ""}, {"GITHUB_RUN_ATTEMPT": "2"}, {"GITHUB_RUN_ID": "../456"}, {"GH_TOKEN": ""}]:
            for mode in ["sign-watch", "sign-cancel"]:
                with self.subTest(changes=changes, mode=mode):
                    result, output, transport, _, _ = self.main(mode, [], changes)
                    # The watch gives up green; a cancel that was never asked for is a refused one.
                    self.assertEqual((result, output, transport.requests), (0 if mode == "sign-watch" else 1, "", []))

    def test_an_unknown_mode_does_nothing(self):
        result, output, transport, _, text = self.main("sign-everything", [])
        self.assertEqual((result, output, transport.requests), (0, "", []))
        self.assertIn("::warning::", text)


if __name__ == "__main__":
    unittest.main()
