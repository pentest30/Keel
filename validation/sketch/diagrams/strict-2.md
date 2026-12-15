# Sketch counterexamples

2 message(s); properties: no-loss, at-most-once, ack-after-persist, no-ghost, quiescence.

## Minimal under no-loss, at-most-once and ack-after-persist alone, and not minimal here

### `handler: send; tx(B) | scan: none | consumer: check(I); tx(E+I)` breaks no-ghost

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Broker as broker
    participant C1 as consumer
    R1->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I) of 1
    Note over R1,C1: no-ghost is broken here
```

### `handler: tx(O); tx(B) | scan: scan(O){send} | consumer: check(I); tx(E+I)` breaks no-ghost

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    R1->>DB: commits tx(O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I) of 1
    Note over R1,C1: no-ghost is broken here
```

### `handler: tx(B+O) | scan: scan(O){send} | consumer: check(I); tx(E+I)` breaks quiescence

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    rect rgb(255, 221, 221)
        Note over R1,Scan: CRASH: requests in progress and the scan stop
    end
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I) of 1
    C1->>Broker: done with 1, no ack: redelivered
    loop forever: quiescence never holds
        Scan->>DB: picks row 1
        Scan->>Broker: message 1
        Broker->>C1: message 1
        C1->>DB: check(I) of 1: recorded, skip
        Note over C1: tx(E+I) of 1 skipped
        C1->>Broker: done with 1, no ack: redelivered
    end
```

## [1] size 9: `handler: tx(B+O) | scan: scan(O){send; mark} | consumer: check(I); tx(E+I); ack`

### Without O from the handler's tx(B+O): breaks no-loss

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant R2 as request 2
    participant DB as database
    R1->>DB: commits tx(B)
    R2->>DB: commits tx(B)
    Note over R1,DB: nothing more can happen, and no-loss never holds
```

### Without the scan's send: breaks no-loss

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>DB: marks row 1
    rect rgb(255, 221, 221)
        Note over R1,Scan: CRASH: requests in progress and the scan stop
    end
    Note over R1,Scan: nothing more can happen, and no-loss never holds
```

### Without the scan's mark: breaks quiescence

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    rect rgb(255, 221, 221)
        Note over R1,Scan: CRASH: requests in progress and the scan stop
    end
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I) of 1
    C1->>Broker: ack 1
    Note over C1: done with 1
    loop forever: quiescence never holds
        Scan->>DB: picks row 1
        Scan->>Broker: message 1
        Broker->>C1: message 1
        C1->>DB: check(I) of 1: recorded, skip
        Note over C1: tx(E+I) of 1 skipped
        C1->>Broker: ack 1
        Note over C1: done with 1
    end
```

### Without the consumer's check(I): breaks at-most-once

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: commits tx(E+I) of 1
    rect rgb(255, 221, 221)
        Note over C1: CRASH: an unacknowledged message goes back
    end
    Broker->>C1: message 1
    C1->>DB: commits tx(E+I) of 1
    Note over R1,C1: at-most-once is broken here
```

### Without I from the consumer's tx(E+I): breaks at-most-once

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E) of 1
    rect rgb(255, 221, 221)
        Note over C1: CRASH: an unacknowledged message goes back
    end
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E) of 1
    Note over R1,C1: at-most-once is broken here
```

### Without the consumer's ack: breaks quiescence

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: marks row 1
    rect rgb(255, 221, 221)
        Note over R1,Scan: CRASH: requests in progress and the scan stop
    end
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I) of 1
    C1->>Broker: done with 1, no ack: redelivered
    loop forever: quiescence never holds
        Broker->>C1: message 1
        C1->>DB: check(I) of 1: recorded, skip
        Note over C1: tx(E+I) of 1 skipped
        C1->>Broker: done with 1, no ack: redelivered
    end
```
