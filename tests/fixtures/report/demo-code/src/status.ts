// The status row of each user, in a database.

export type Status = "offline" | "online" | "busy";

export class StatusStore {
  private rows = new Map<string, Status>();

  async load(user: string): Promise<Status> {
    return this.rows.get(user) ?? "offline";
  }

  // Saves the new status unless the value loaded is busy or already the new one.
  async save(user: string, loaded: Status, next: Status): Promise<void> {
    if (loaded === "busy" || loaded === next) return;
    this.rows.set(user, next);
  }
}
