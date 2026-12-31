// Just the W3C WebDriver calls the end-to-end specs use, over tauri-driver.

/** The W3C key for an element reference in WebDriver responses. */
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

/** WebDriver's codes for keys, for `type`. Modifiers stay down until RELEASE. */
export const ENTER = "\uE007";
export const CONTROL = "\uE009";
export const RELEASE = "\uE000";

async function call(
  base: string,
  method: "GET" | "POST" | "DELETE",
  path: string,
  body?: unknown,
): Promise<unknown> {
  const response = await fetch(base + path, {
    method,
    headers: { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const json = (await response.json()) as {
    value?: { error?: string; message?: string };
  };
  if (!response.ok || json.value?.error !== undefined) {
    throw new Error(`${method} ${path}: ${JSON.stringify(json.value)}`);
  }
  return json.value;
}

export class Session {
  private constructor(
    private readonly base: string,
    private readonly id: string,
  ) {}

  /** Starts `application` (the built files.exe) under tauri-driver at `base`. */
  static async start(base: string, application: string): Promise<Session> {
    const value = (await call(base, "POST", "/session", {
      capabilities: { alwaysMatch: { "tauri:options": { application } } },
    })) as { sessionId: string };
    return new Session(base, value.sessionId);
  }

  /** Runs `script` (a function body; `return` gives the result) in the page. */
  async execute<T>(script: string, args: unknown[] = []): Promise<T> {
    return (await this.command("POST", "/execute/sync", { script, args })) as T;
  }

  /** Like `execute`; the script calls its last argument with the result. */
  async executeAsync<T>(script: string, args: unknown[] = []): Promise<T> {
    return (await this.command("POST", "/execute/async", {
      script,
      args,
    })) as T;
  }

  async find(css: string): Promise<string> {
    const value = (await this.command("POST", "/element", {
      using: "css selector",
      value: css,
    })) as Record<string, string>;
    const element = value[ELEMENT];
    if (element === undefined) throw new Error(`no element for ${css}`);
    return element;
  }

  async click(element: string): Promise<void> {
    await this.command("POST", `/element/${element}/click`, {});
  }

  async clear(element: string): Promise<void> {
    await this.command("POST", `/element/${element}/clear`, {});
  }

  /** Types `text` into the element as real key presses. */
  async type(element: string, text: string): Promise<void> {
    await this.command("POST", `/element/${element}/value`, { text });
  }

  async setScriptTimeout(ms: number): Promise<void> {
    await this.command("POST", "/timeouts", { script: ms });
  }

  /** The window the session drives, and every window the app has open. */
  async windowHandle(): Promise<string> {
    return (await this.command("GET", "/window")) as string;
  }

  async windowHandles(): Promise<string[]> {
    return (await this.command("GET", "/window/handles")) as string[];
  }

  async switchToWindow(handle: string): Promise<void> {
    await this.command("POST", "/window", { handle });
  }

  async end(): Promise<void> {
    await call(this.base, "DELETE", `/session/${this.id}`);
  }

  private command(
    method: "GET" | "POST" | "DELETE",
    path: string,
    body?: unknown,
  ): Promise<unknown> {
    return call(this.base, method, `/session/${this.id}${path}`, body);
  }
}

/** Polls `condition` (a JavaScript expression) in the page until it holds. */
export async function waitFor(
  session: Session,
  condition: string,
  timeoutMs: number,
): Promise<void> {
  const end = Date.now() + timeoutMs;
  while (Date.now() < end) {
    if (await session.execute<boolean>(`return Boolean(${condition});`)) return;
    await Bun.sleep(50);
  }
  throw new Error(`timed out after ${timeoutMs} ms waiting for ${condition}`);
}

export function check(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}
