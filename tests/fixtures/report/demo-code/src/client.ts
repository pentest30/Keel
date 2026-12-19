// The client side: it opens a connection, sends heartbeats while connected, and closes.

export interface Transport {
  open(): Promise<string>;
  send(connection: string, message: "heartbeat"): void;
  close(connection: string): Promise<void>;
}

export async function connect(transport: Transport, periodMs: number): Promise<() => Promise<void>> {
  const connection = await transport.open();
  const timer = setInterval(() => transport.send(connection, "heartbeat"), periodMs);
  return async () => {
    clearInterval(timer);
    await transport.close(connection);
  };
}
