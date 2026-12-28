UPDATE items SET blocking = 1 WHERE ext_id IS NOT NULL AND lane = 'soon' AND state IN ('open', 'selected');
