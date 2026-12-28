UPDATE items SET blocking = 1 WHERE ext_id IS NOT NULL AND lane IS NULL AND state IN ('open', 'selected');
