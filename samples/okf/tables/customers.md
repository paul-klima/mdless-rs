---
type: BigQuery Table
title: Customers
description: One row per registered customer.
resource: https://console.cloud.google.com/bigquery?p=shop&d=core&t=customers
tags: [core, pii]
timestamp: 2026-05-14T09:30:00Z
---

# Schema

| Column        | Type      | Description                 |
|---------------|-----------|-----------------------------|
| `customer_id` | STRING    | Primary key                 |
| `created_at`  | TIMESTAMP | Registration time (UTC)     |
| `country`     | STRING    | ISO 3166-1 alpha-2          |

# Joins

* [Orders](orders.md) on `customer_id`.

# Citations

* Data catalog entry, 2026-05-14.
