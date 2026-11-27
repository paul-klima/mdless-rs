---
type: Metric
title: Revenue
description: Net revenue per day, after cancellations and refunds.
generated:
  by: human:paul
  at: 2026-11-18
verified:
  - by: human:anna
    at: 2026-11-19T10:00:00Z
stale_after: 2027-11-18
x-acme-owner: finance-data
---

# Definition

Sum of `amount` of [orders](/tables/orders.md) with status `paid`, minus refunds,
grouped by the order date in Europe/Vienna.

# Caveats

* Refunds arrive up to 14 days late; recent days are revised.
* See the [schema](/tables/orders.md#schema) for the status values.
