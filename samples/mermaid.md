# Mermaid Diagram Samples

Rendered with the `ascii` feature (`make build`). Every block that cannot be
drawn faithfully falls back to the raw code block.

## Flowchart

```mermaid
graph TD;
    A[Start] --> B{Decision};
    B -->|Yes| C[Do something];
    B -->|No| D[Do something else];
    C --> E[End];
    D --> E;
```

## Flowchart: edge-label forms, chains and `&`

```mermaid
flowchart TD
    A[Order] -- paid --> B[Ship] -- sent --> C[Done]
    A -. cancel .-> X[Refund]
    X==escalate==>S[Support]
```

```mermaid
flowchart TD
    Web & Mobile --> API[API gateway]
    API --> DB[(Database)]
```

## Flowchart: shapes, quotes, HTML, subgraphs, directives

```mermaid
---
title: ignored front matter
---
%%{init: {"theme": "dark"}}%%
flowchart TD
    subgraph Input
        direction LR
        A["Stripe API response:<br/>status = processing"]
    end
    A --> B((<b>lpms</b> sync))
    B --> C{{retry?}}
    C -->|yes| B
    C -->|no| D>Done]
    E[foo -- bar] --> D
    style A fill:#f90
    classDef hot fill:#f00
    click D callback
```

## Sequence Diagram

```mermaid
sequenceDiagram
    participant Alice
    participant Bob
    Alice->>Bob: Hello Bob!
    Bob-->>Alice: Hi Alice!
    Alice-)Bob: async ping
    Bob--)Alice: async pong
    Alice->Bob: open arrow
    Bob-xAlice: cross (drawn as a normal arrow)
```

## Sequence Diagram: notes, self-messages, aliases

```mermaid
sequenceDiagram
    actor U as User
    participant Webapp
    participant API-GW
    U->>U: Select SEPA
    U->>+Webapp: confirmPayment(clientSecret)
    Note over Webapp: buildPaymentData()<br/>Extract IBAN<br/>Build billing details
    Webapp->>API-GW: POST /v1/payment_methods
    API-GW-->>API-GW: validate
    Note right of API-GW: async
    API-GW-->>-Webapp: status processing
    Note left of Webapp: waits
    Webapp-->>U: Handle result
    Note over U,API-GW: one note spanning all participants
```

## Sequence Diagram: wide characters in notes

```mermaid
sequenceDiagram
    Client->>Server: Anfrage für Größe
    Note over Server: 日本語のメモ<br/>🎉 emoji ok
    Server-->>Client: Antwort
```

## Class Diagram

```mermaid
classDiagram
    Animal <|-- Duck
    Animal <|-- Fish
    Animal : +int age
    Animal : +String gender
    Duck : +String beakColor
    Duck : +swim()
    Fish : +int sizeInFeet
    Fish : +canEat()
```

## State Diagram

```mermaid
stateDiagram-v2
    [*] --> Still
    Still --> Moving
    Moving --> Crash
    Crash --> [*]
```

## Git Graph

```mermaid
gitGraph
    commit
    commit
    branch develop
    checkout develop
    commit
    commit
    checkout main
    merge develop
    commit
```

## Malformed (falls back to code block)

```mermaid
this is not valid mermaid !!!@@@ {}{}{}
```

## Unsupported Type (falls back to code block)

```mermaid
pie title Pets
    "Dogs" : 386
    "Cats" : 85
    "Rats" : 15
```

## Partly unreadable (falls back instead of dropping the edge)

```mermaid
flowchart LR
    A --> B
    B <--> C
```

## Panicking input (falls back silently)

```mermaid
sequenceDiaram
    A->>A: typo in the header
```

## Wide diagram (raw code in terminals narrower than ~95 columns)

```mermaid
flowchart LR
    A[Alpha] --> B[Bravo] --> C[Charlie] --> D[Delta] --> E[Echo] --> F[Foxtrot] --> G[Golf]
```

## Arrow-Style Flow (untagged code block)

```
Firebase Auth (signIn/signUp)
    → getIdToken()
    → Bearer token in prepareHeaders
    → API calls to app-api.example.com
    → baseQueryWithReauth handles token refresh
```

## Inside a blockquote and a list

> A diagram keeps the quote gutter:
>
> ```mermaid
> graph LR
>     Q1[Quoted] --> Q2[Diagram]
> ```

- A list item with a diagram:

  ```mermaid
  sequenceDiagram
      L->>M: in a list
      Note over M: indented
  ```

- Second item
