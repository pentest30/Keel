// The requests of the interface. Each goes to the page's own origin: the interface fetches
// nothing from anywhere else.

export class ApiError extends Error {
  readonly status: number;
  /** What Keel says is wrong, one entry per error. */
  readonly errors: readonly string[];
  constructor(status: number, errors: readonly string[]) {
    super(errors.join("; "));
    this.status = status;
    this.errors = errors;
  }
}

async function failure(r: Response): Promise<ApiError> {
  const statusLine = [`${r.status} ${r.statusText}`.trim()];
  try {
    const body = (await r.json()) as { errors?: string[] }; // the server's error envelope
    return new ApiError(r.status, body.errors?.length ? body.errors : statusLine);
  } catch {
    return new ApiError(r.status, statusLine);
  }
}

export async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url, { headers: { Accept: "application/json" } });
  if (!r.ok) throw await failure(r);
  return (await r.json()) as T;
}

export async function getText(url: string): Promise<string> {
  const r = await fetch(url);
  if (!r.ok) throw await failure(r);
  return r.text();
}

/** Sends a JSON text as it is, or no body. */
export async function postText<T>(url: string, body?: string): Promise<T> {
  const r = await fetch(url, {
    method: "POST",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    ...(body === undefined ? {} : { body }),
  });
  if (!r.ok) throw await failure(r);
  return (await r.json()) as T;
}

export async function postJson<T>(url: string, body: unknown): Promise<T> {
  return postText<T>(url, JSON.stringify(body));
}

/** What went wrong, one entry per error. */
export function errorsOf(error: Error): readonly string[] {
  return error instanceof ApiError ? error.errors : [error.message];
}
