// The connection handlers of the presence hub.

import { Registry } from "./registry";
import { StatusStore } from "./status";

export class PresenceHub {
  constructor(
    private registry: Registry,
    private status: StatusStore,
    private clock: () => number,
  ) {}

  async onOpen(user: string, connection: string): Promise<void> {
    await this.registry.write(user, connection, this.clock());
    const loaded = await this.status.load(user);
    await this.status.save(user, loaded, "online");
  }

  async onClose(user: string, connection: string): Promise<void> {
    await this.registry.remove(user, connection);
    const { fresh, expired } = await this.registry.read(user, this.clock());
    await this.registry.purge(user, expired);
    if (fresh.length > 0) return;
    const loaded = await this.status.load(user);
    await this.status.save(user, loaded, "offline");
  }

  async onHeartbeat(user: string, connection: string): Promise<void> {
    await this.registry.write(user, connection, this.clock());
  }
}
