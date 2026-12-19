// A demo code base for Keel's tests: a chat service that shows each user's presence.
// It is written for the presence sketch's fixtures and is not a real service.

export type Entry = { connection: string; refreshedAt: number };

export class Registry {
  private entries = new Map<string, Map<string, Entry>>();

  constructor(private ttlMs: number) {}

  async write(user: string, connection: string, now: number): Promise<void> {
    const mine = this.entries.get(user) ?? new Map<string, Entry>();
    mine.set(connection, { connection, refreshedAt: now });
    this.entries.set(user, mine);
  }

  async remove(user: string, connection: string): Promise<void> {
    this.entries.get(user)?.delete(connection);
  }

  async read(user: string, now: number): Promise<{ fresh: string[]; expired: string[] }> {
    const all = [...(this.entries.get(user)?.values() ?? [])];
    const fresh = all.filter((e) => now - e.refreshedAt < this.ttlMs).map((e) => e.connection);
    const expired = all.filter((e) => now - e.refreshedAt >= this.ttlMs).map((e) => e.connection);
    return { fresh, expired };
  }

  async purge(user: string, connections: string[]): Promise<void> {
    for (const c of connections) this.entries.get(user)?.delete(c);
  }
}
