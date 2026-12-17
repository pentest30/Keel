# Sketch counterexamples

2 message(s), two changes to one business row, two concurrent consumers (unique constraint available), the effect sets a value (versioned write available), producer fixed to tx(B+O) and scan(O){send; mark}, FIFO broker taking messages back at the head, scan in commit order; properties: every-change, ack-after-persist, no-ghost, quiescence, rows-settle, converges.

## [1] size 8: `handler: tx(B+O) | scan: scan(O){send; mark} | consumer: tx(E>v); ack`

### Without O from the handler's tx(B+O): breaks every-change

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant R2 as request 2
    participant DB as database
    R1->>DB: commits tx(B)
    R2->>DB: commits tx(B)
    Note over R1,DB: nothing more can happen, and every-change never holds
```

### Without the scan's send: breaks every-change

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
    Note over R1,Scan: nothing more can happen, and every-change never holds
```

### Without the scan's mark: breaks every-change

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant R2 as request 2
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R2->>DB: commits tx(B+O)
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 2
    Scan->>Broker: message 2
    Broker->>C1: message 2
    C1->>DB: commits tx(E>v) of 2
    loop forever: every-change never holds
        Scan->>DB: picks row 2
        Scan->>Broker: message 2
        C1->>Broker: ack 2
        Broker->>C2: message 2
        C2->>DB: tx(E>v) of 2: not newer, no write
        Scan->>DB: picks row 2
        Scan->>Broker: message 2
        Note over C1: done with 2
        C2->>Broker: ack 2
        Broker->>C1: message 2
        C1->>DB: tx(E>v) of 2: not newer, no write
        Note over C2: done with 2
    end
```

### Without the version condition of the consumer's tx(E>v): breaks converges

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant R2 as request 2
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    R2->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: marks row 1
    Scan->>DB: picks row 2
    Scan->>Broker: message 2
    Scan->>DB: marks row 2
    Broker->>C1: message 1
    Broker->>C2: message 2
    C2->>DB: commits tx(E) of 2
    C1->>DB: commits tx(E) of 1
    C1->>Broker: ack 1
    Note over C1: done with 1
    C2->>Broker: ack 2
    Note over C2: done with 2
    Note over R1,C2: nothing more can happen, and converges never holds
```

### Without the consumer's ack: breaks every-change

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant R2 as request 2
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R2->>DB: commits tx(B+O)
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 2
    Scan->>Broker: message 2
    rect rgb(255, 221, 221)
        Note over R1,Scan: CRASH: requests in progress and the scan stop
    end
    Scan->>DB: picks row 2
    Scan->>Broker: message 2
    Scan->>DB: marks row 2
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: marks row 1
    Broker->>C1: message 2
    C1->>DB: commits tx(E>v) of 2
    loop forever: every-change never holds
        C1->>Broker: done with 2, no ack: redelivered
        Broker->>C1: message 2
        Broker->>C2: message 2
        C2->>DB: tx(E>v) of 2: not newer, no write
        C1->>DB: tx(E>v) of 2: not newer, no write
        C2->>Broker: done with 2, no ack: redelivered
    end
```
