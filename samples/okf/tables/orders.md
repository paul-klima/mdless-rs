---
type: BigQuery Table
title: Orders
description: One row per order, including cancelled ones.
resource: https://console.cloud.google.com/bigquery?p=shop&d=core&t=orders
tags: [core]
status: draft
generated:
  by: catalog-agent/1.4
  at: 2026-11-02T08:00:00Z
verified:
  - by: process:schema-check
    at: 2026-11-02T08:05:00Z
sources:
  - id: ddl
    resource: https://github.com/example/shop/blob/main/sql/orders.sql
    title: Table DDL
---

# Schema

| Column        | Type    | Description                       |
|---------------|---------|-----------------------------------|
| `order_id`    | STRING  | Primary key                       |
| `customer_id` | STRING  | See [Customers](/tables/customers.md) |
| `amount`      | NUMERIC | Gross amount in EUR               |
| `status`      | STRING  | `open`, `paid`, `cancelled`       |

# Usage

Revenue is computed in [Revenue](../metrics/revenue.md#definition).
