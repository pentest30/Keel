# Sketch counterexamples

2 message(s), two changes to one business row; properties: every-change, at-most-once, ack-after-persist, no-ghost, quiescence, rows-settle.

## Minimal with one change per business row, and not minimal here

### `handler: tx(B) | scan: scan(B){send; mark} | consumer: check(I); tx(E+I); ack` breaks every-change

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant R2 as request 2
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    R1->>DB: commits tx(B)
    R2->>DB: commits tx(B)
    Scan->>DB: reads the row: last change is change 2
    Scan->>Broker: message 2
    Scan->>DB: marks the row
    Broker->>C1: message 2
    C1->>DB: check(I) of 2: not recorded
    C1->>DB: commits tx(E+I) of 2
    C1->>Broker: ack 2
    Note over C1: done with 2
    Note over R1,C1: nothing more can happen, and every-change never holds
```

## [1] size 9: `handler: tx(B+O) | scan: scan(O){send; mark} | consumer: check(I); tx(E+I); ack`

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
