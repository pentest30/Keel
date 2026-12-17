# Sketch counterexamples

1 message(s), two concurrent consumers (unique constraint available), one transient database error, the consumer's error handler a hole; properties: no-loss, at-most-once, ack-after-persist, no-ghost, quiescence.

## Minimal without database errors, and not minimal here

### `handler: tx(B+O) | scan: scan(O){send; mark} | consumer: tx(E+I!); ack` breaks quiescence

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: marks row 1
    Broker->>C1: message 1
    C1->>DB: commits tx(E+I!) of 1
    rect rgb(255, 221, 221)
        Note over C1: CRASH: an unacknowledged message goes back
    end
    loop forever: quiescence never holds
        Broker->>C1: message 1
        C1->>DB: tx(E+I!) of 1: UNIQUE VIOLATION, raised, no ack
        C1->>Broker: done with 1, no ack: redelivered
        Broker->>C2: message 1
        C2->>DB: tx(E+I!) of 1: UNIQUE VIOLATION, raised, no ack
        C2->>Broker: done with 1, no ack: redelivered
    end
```

## [1] size 9: `handler: tx(B+O) | scan: scan(O){send; mark} | consumer: tx(E+I!) | on error: ack on a unique violation only`

### Without O from the handler's tx(B+O): breaks no-loss

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    R1->>DB: commits tx(B)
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
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: commits tx(E+I!) of 1
    C1->>Broker: done with 1, no ack: redelivered
    Broker->>C1: message 1
    loop forever: quiescence never holds
        Scan->>DB: picks row 1
        Scan->>Broker: message 1
        C1->>DB: tx(E+I!) of 1: UNIQUE VIOLATION, caught, ack
        Broker->>C2: message 1
        C2->>DB: tx(E+I!) of 1: UNIQUE VIOLATION, caught, ack
        Scan->>DB: picks row 1
        Scan->>Broker: message 1
        Note over C1: done with 1
        Broker->>C1: message 1
        Note over C2: done with 1
    end
```

### Without the consumer's error handler: breaks quiescence

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: marks row 1
    Broker->>C1: message 1
    C1->>DB: commits tx(E+I!) of 1
    loop forever: quiescence never holds
        C1->>Broker: done with 1, no ack: redelivered
        Broker->>C1: message 1
        C1->>DB: tx(E+I!) of 1: UNIQUE VIOLATION, raised, no ack
        C1->>Broker: done with 1, no ack: redelivered
        Broker->>C2: message 1
        C2->>DB: tx(E+I!) of 1: UNIQUE VIOLATION, raised, no ack
        C2->>Broker: done with 1, no ack: redelivered
        Broker->>C1: message 1
        C1->>DB: tx(E+I!) of 1: UNIQUE VIOLATION, raised, no ack
    end
```

### Without the unique constraint of the consumer's tx(E+I!): breaks at-most-once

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
    C1->>Broker: done with 1, no ack: redelivered
    Broker->>C1: message 1
    C1->>DB: commits tx(E+I) of 1
    Note over R1,C1: at-most-once is broken here
```

### Without I from the consumer's tx(E+I!): breaks at-most-once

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
    C1->>DB: commits tx(E) of 1
    C1->>Broker: done with 1, no ack: redelivered
    Broker->>C1: message 1
    C1->>DB: commits tx(E) of 1
    Note over R1,C1: at-most-once is broken here
```

## [2] size 10: `handler: tx(B+O) | scan: scan(O){send; mark} | consumer: check(I); tx(E+I!); ack`

### Without O from the handler's tx(B+O): breaks no-loss

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    R1->>DB: commits tx(B)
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
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I!) of 1
    C1->>Broker: ack 1
    Note over C1: done with 1
    loop forever: quiescence never holds
        Scan->>DB: picks row 1
        Scan->>Broker: message 1
        Broker->>C1: message 1
        C1->>DB: check(I) of 1: recorded, skip
        Scan->>DB: picks row 1
        Scan->>Broker: message 1
        Broker->>C2: message 1
        C2->>DB: check(I) of 1: recorded, skip
        Note over C1: tx(E+I!) of 1 skipped
        C1->>Broker: ack 1
        Note over C1: done with 1
        Note over C2: tx(E+I!) of 1 skipped
        C2->>Broker: ack 1
        Note over C2: done with 1
    end
```

### Without the consumer's check(I): breaks quiescence

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: marks row 1
    Broker->>C1: message 1
    C1->>DB: commits tx(E+I!) of 1
    rect rgb(255, 221, 221)
        Note over C1: CRASH: an unacknowledged message goes back
    end
    loop forever: quiescence never holds
        Broker->>C1: message 1
        C1->>DB: tx(E+I!) of 1: UNIQUE VIOLATION, raised, no ack
        C1->>Broker: done with 1, no ack: redelivered
        Broker->>C2: message 1
        C2->>DB: tx(E+I!) of 1: UNIQUE VIOLATION, raised, no ack
        C2->>Broker: done with 1, no ack: redelivered
    end
```

### Without the unique constraint of the consumer's tx(E+I!): breaks at-most-once

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    rect rgb(255, 221, 221)
        Note over R1,Scan: CRASH: requests in progress and the scan stop
    end
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    Broker->>C2: message 1
    C2->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I) of 1
    C2->>DB: commits tx(E+I) of 1
    Note over R1,C2: at-most-once is broken here
```

### Without I from the consumer's tx(E+I!): breaks at-most-once

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E) of 1
    rect rgb(255, 221, 221)
        C1-xBroker: ack 1 LOST
    end
    Broker->>C2: message 1
    C2->>DB: check(I) of 1: not recorded
    C2->>DB: commits tx(E) of 1
    Note over R1,C2: at-most-once is broken here
```

### Without the consumer's ack: breaks quiescence

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: marks row 1
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I!) of 1
    C1->>Broker: done with 1, no ack: redelivered
    loop forever: quiescence never holds
        Broker->>C1: message 1
        C1->>DB: check(I) of 1: recorded, skip
        Note over C1: tx(E+I!) of 1 skipped
        C1->>Broker: done with 1, no ack: redelivered
        Broker->>C2: message 1
        C2->>DB: check(I) of 1: recorded, skip
        Note over C2: tx(E+I!) of 1 skipped
        C2->>Broker: done with 1, no ack: redelivered
    end
```
