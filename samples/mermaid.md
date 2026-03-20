# Mermaid Diagram Samples

## Flowchart

```mermaid
graph TD;
    A[Start] --> B{Decision};
    B -->|Yes| C[Do something];
    B -->|No| D[Do something else];
    C --> E[End];
    D --> E;
```

## Sequence Diagram

```mermaid
sequenceDiagram
    participant Alice
    participant Bob
    Alice->>Bob: Hello Bob!
    Bob-->>Alice: Hi Alice!
    Alice->>Bob: How are you?
    Bob-->>Alice: Good, thanks!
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

## Malformed (should fall back to code block)

```mermaid
this is not valid mermaid !!!@@@ {}{}{}
```

## Unsupported Type (should fall back to code block)

```mermaid
pie title Pets
    "Dogs" : 386
    "Cats" : 85
    "Rats" : 15
```

## Sequence Diagram with Notes and BR

```mermaid
sequenceDiagram
    participant User
    participant Webapp
    participant SDK
    User->>Webapp: confirmPayment<br/>with params
    Note over Webapp: buildPaymentData()<br/>Extract IBAN<br/>Build billing
    Webapp->>SDK: ConfirmParams
    SDK-->>Webapp: result
    Webapp-->>User: Handle result
```

## Arrow-Style Flow (untagged code block)

```
Firebase Auth (signIn/signUp)
    → getIdToken()
    → Bearer token in prepareHeaders
    → API calls to app-api.example.com
    → baseQueryWithReauth handles token refresh
```
