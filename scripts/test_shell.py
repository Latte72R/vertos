#!/usr/bin/env python3

import os
import select
import subprocess
import sys
import time

YES_OUTPUT = b"y\r\ny\r\n"


class ShellTest:
    def __init__(self, kernel: str) -> None:
        self.output = bytearray()
        self.process = subprocess.Popen(
            ["./scripts/run.sh", kernel],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )

    def read_until(self, expected: bytes, start: int = 0, timeout: float = 10.0) -> int:
        assert self.process.stdout is not None
        deadline = time.monotonic() + timeout

        while (index := self.output.find(expected, start)) == -1:
            # A match may straddle two reads.
            start = max(start, len(self.output) - len(expected) + 1)
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError(f"did not receive {expected!r}")

            ready, _, _ = select.select([self.process.stdout], [], [], remaining)
            if not ready:
                continue

            chunk = os.read(self.process.stdout.fileno(), 4096)
            if not chunk:
                raise RuntimeError(f"QEMU exited with {self.process.poll()} before {expected!r}")
            self.output.extend(chunk)
        return index + len(expected)

    def command(self, command: str, expected: bytes, *following: bytes) -> None:
        self.send(command.encode("ascii") + b"\r", expected, *following)

    def send(self, data: bytes, expected: bytes, *following: bytes) -> None:
        assert self.process.stdin is not None
        start = len(self.output)
        self.process.stdin.write(data)
        self.process.stdin.flush()

        for marker in (expected, *following):
            try:
                start = self.read_until(marker, start=start)
            except TimeoutError as error:
                raise TimeoutError(f"input {data!r} did not produce {marker!r}") from error

    def finish(self) -> None:
        assert self.process.stdin is not None
        self.process.stdin.write(b"poweroff\r")
        self.process.stdin.flush()
        return_code = self.process.wait(timeout=10.0)
        if return_code != 0:
            raise RuntimeError(f"QEMU exited with {return_code}")

    def close(self) -> None:
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()


def main() -> int:
    if len(sys.argv) != 2:
        print(f"usage: {sys.argv[0]} KERNEL", file=sys.stderr)
        return 2

    test = ShellTest(sys.argv[1])
    try:
        test.read_until(b"OpenSBI v1.9\r\n")
        test.read_until(b"Boot HART Base ISA          : rv64imac\r\n")
        test.read_until(b"vertos> ")
        test.send(b"echo cancelled\x03", b"^C\r\nvertos> ")
        test.command("help", b"arrow keys edit input and history")
        test.send(
            b"echo hllo" + b"\x1b[D" * 4 + b"\x1b[C" + b"e\r",
            b"\r\nhello\r\nvertos> ",
        )
        test.send(b"\x1b[A\r", b"\r\nhello\r\nvertos> ")
        test.send(
            b"\x1b[A\x1b[Becho arrows\r",
            b"\r\narrows\r\nvertos> ",
        )
        test.send(b"echo axb\x1b[D\x7f\r", b"\x1b[1Db \x1b[2D\r\nab\r\nvertos> ")
        test.command("ps", b"1    0    runnable")
        test.command("kill", b"usage: kill [-9|-KILL|-STOP|-CONT] <pid>")
        test.command("ps &", b"cannot run shell built-in in background\r\nvertos> ")
        start = len(test.output)
        test.command("workers", b"vertos> ")
        lines = bytes(test.output[start:]).splitlines()
        if b"running workers" in test.output[start:]:
            raise RuntimeError("foreground workers printed a startup notification")
        for worker in (1, 2):
            if f"[{worker + 1}] exited 0".encode() not in lines:
                raise RuntimeError(f"worker {worker} did not exit normally")
            for step in range(10):
                if lines.count(f"[worker {worker}] step {step}".encode()) != 1:
                    raise RuntimeError(f"invalid output for worker {worker} step {step}")
        start = len(test.output)
        test.command("yes", YES_OUTPUT)
        test.send(b"\x1a", b"[4] stopped\r\nvertos> ")
        if b"running yes" in test.output[start:]:
            raise RuntimeError("foreground yes printed a startup notification")
        test.command("jobs", b"[4] stopped")
        test.command("bg", b"[4] running", YES_OUTPUT)
        test.command("fg", b"[4] foreground", YES_OUTPUT)
        test.send(b"\x03", b"[4] interrupted\r\nvertos> ")
        test.command("jobs", b"no jobs")
        test.command("yes", YES_OUTPUT)
        test.send(b"\x1a", b"[5] stopped\r\nvertos> ")
        test.command("kill 5", b"[5] terminated")
        test.command("yes &", b"[6] running yes", YES_OUTPUT)
        test.command("kill -STOP 6", b"[6] stopped")
        test.command("kill -9 6", b"[6] killed")
        test.command("yes &", b"[7] running yes", YES_OUTPUT)
        test.command("kill -STOP 7", b"[7] stopped")
        test.command("kill -CONT 7", b"[7] running", YES_OUTPUT)
        test.command("kill -KILL 7", b"[7] killed\r\nvertos> ")
        start = len(test.output)
        test.command("workers &", b"vertos> ")
        if b"[8,9] running workers\r\n" not in test.output[start:]:
            raise RuntimeError("background workers did not start")
        start = len(test.output)
        test.command("wait", b"vertos> ")
        for status in (b"[8] exited 0\r\n", b"[9] exited 0\r\n"):
            if status not in test.output[start:]:
                raise RuntimeError(f"wait missed {status!r}")
        test.command("echo hello", b"echo hello\r\nhello\r\nvertos> ")

        # Ctrl+C must only interrupt the foreground job.
        test.command("yes", YES_OUTPUT)
        test.send(b"\x1a", b"[10] stopped\r\nvertos> ")
        test.command("bg", b"[10] running", YES_OUTPUT)
        # PID 10 already prints y, so queue Ctrl+C immediately after the command.
        test.send(b"yes\r\x03", b"[11] interrupted", YES_OUTPUT)
        test.command("jobs", b"[10] running")
        test.command("fg 10", b"[10] foreground", YES_OUTPUT)
        test.send(b"\x03", b"[10] interrupted\r\nvertos> ")
        test.command("jobs", b"no jobs\r\nvertos> ")
        test.finish()
    except Exception as error:
        print(test.output[-4096:].decode("utf-8", errors="replace"), file=sys.stderr)
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    finally:
        test.close()

    print("PASS: U-mode shell, job control, and preemptive processes")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
