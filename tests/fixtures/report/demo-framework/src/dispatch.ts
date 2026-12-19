// A demo framework for Keel's tests: it reads a connection's messages one at a time.
// Written for the presence sketch's fixtures; it is not a real framework.

export type Call = () => Promise<void>;

export class Dispatcher {
  private pending: Promise<void> = Promise.resolve();

  // Runs the call inline up to its first real await, then reads the next message:
  // a call's first step comes before the next message is read.
  dispatch(call: Call): void {
    const running = call();
    this.pending = this.pending.then(() => running);
  }

  // The close path does not wait for the call in progress: it starts the close handler
  // as soon as the connection is gone.
  async close(onClose: () => Promise<void>): Promise<void> {
    await onClose();
  }
}
