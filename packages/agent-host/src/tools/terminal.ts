// One approved shell command: a minimal environment with none of the app's
// secrets, a time limit, an output limit, and a process group that Stop kills.

import { spawn } from "node:child_process";
import { StringDecoder } from "node:string_decoder";

export const COMMAND_TIMEOUT_MS = 120_000;
export const OUTPUT_LIMIT = 32 * 1024;

const KEPT = [
  "HOME",
  "USER",
  "LOGNAME",
  "LANG",
  "LC_ALL",
  "TMPDIR",
  "SystemRoot",
  "ComSpec",
  "USERPROFILE",
  "TEMP",
  "TMP",
];

export function commandEnv(
  source: NodeJS.ProcessEnv,
  platform: NodeJS.Platform,
): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = {};
  for (const key of KEPT) if (source[key] !== undefined) env[key] = source[key];
  env.PATH =
    platform === "win32"
      ? source.PATH
      : [
          source.PATH,
          "/usr/local/bin",
          "/opt/homebrew/bin",
          "/usr/bin",
          "/bin",
          "/usr/sbin",
          "/sbin",
        ]
          .filter(Boolean)
          .join(":");
  env.TERM = "dumb";
  return env;
}

/** The program and arguments that run one command line. */
export function shellFor(platform: NodeJS.Platform, command: string): [string, string[]] {
  return platform === "win32"
    ? ["powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", command]]
    : ["/bin/sh", ["-c", command]];
}

export interface CommandResult {
  exit_code: number | null;
  /** The signal that ended it, when it did not exit by itself. */
  signal: string | null;
  stdout: string;
  stderr: string;
  /** Either stream was cut at the output limit. */
  truncated: boolean;
  stdout_truncated: boolean;
  stderr_truncated: boolean;
  timed_out: boolean;
  stopped: boolean;
}

export function runCommand(
  command: string,
  cwd: string,
  options: {
    signal?: AbortSignal;
    timeoutMs?: number;
    platform?: NodeJS.Platform;
    env?: NodeJS.ProcessEnv;
  } = {},
): Promise<CommandResult> {
  const platform = options.platform ?? process.platform;
  const [shell, args] = shellFor(platform, command);
  return new Promise((done, reject) => {
    const child = spawn(shell, args, {
      cwd,
      env: commandEnv(options.env ?? process.env, platform),
      stdio: ["ignore", "pipe", "pipe"],
      detached: platform !== "win32",
      windowsHide: true,
    });
    const result: CommandResult = {
      exit_code: null,
      signal: null,
      stdout: "",
      stderr: "",
      truncated: false,
      stdout_truncated: false,
      stderr_truncated: false,
      timed_out: false,
      stopped: false,
    };
    // A character split between two chunks is held until its other half comes.
    const collect = (key: "stdout" | "stderr") => {
      const decoder = new StringDecoder("utf8");
      return (chunk: Buffer) => {
        const room = OUTPUT_LIMIT - result[key].length;
        const text = decoder.write(chunk);
        if (text.length > room) {
          result.truncated = true;
          result[`${key}_truncated`] = true;
        }
        if (room > 0) result[key] += text.slice(0, room);
      };
    };
    child.stdout.on("data", collect("stdout"));
    child.stderr.on("data", collect("stderr"));
    const kill = () => {
      if (child.pid === undefined) return;
      try {
        if (platform === "win32")
          spawn("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
            stdio: "ignore",
            windowsHide: true,
          });
        else process.kill(-child.pid, "SIGKILL");
      } catch {
        /* already gone */
      }
    };
    const timer = setTimeout(() => {
      result.timed_out = true;
      kill();
    }, options.timeoutMs ?? COMMAND_TIMEOUT_MS);
    const stop = () => {
      result.stopped = true;
      kill();
    };
    options.signal?.addEventListener("abort", stop, { once: true });
    if (options.signal?.aborted) stop();
    const finish = () => {
      clearTimeout(timer);
      options.signal?.removeEventListener("abort", stop);
    };
    child.once("error", (error) => {
      finish();
      reject(error);
    });
    child.once("close", (code, signal) => {
      finish();
      result.exit_code = code;
      result.signal = signal;
      done(result);
    });
  });
}
