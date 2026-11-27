---
type: Metric
title: Active customers
description: Customers with at least one order in the last 30 days.
status: deprecated
superseded_by: revenue.md
stale_after: 2026-03-01
generated: { by: catalog-agent/1.2, at: 2026-01-10 }
verified: { by: human:anna, at: 2025-12-01 }
---

# Definition

Distinct `customer_id` of [orders](../tables/orders.md) in a rolling 30-day window.

> [!WARNING]
> Replaced by [Revenue](revenue.md); the old definition double-counted merged accounts.
