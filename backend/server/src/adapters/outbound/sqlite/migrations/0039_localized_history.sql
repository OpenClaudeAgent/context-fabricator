-- The Rust migration reprojects bounded changes from their retained blobs.
-- Only newly populated hunks need index rows. Existing coordinates are stable.
CREATE TRIGGER github_history_hunks_extend AFTER UPDATE OF document ON github_history_evidence BEGIN
    INSERT INTO github_history_hunk_keys (evidence_id, change_index, hunk_index)
    SELECT p.evidence_id,p.change_index,p.hunk_index FROM github_history_hunk_projection p
    WHERE p.evidence_id=new.rowid AND NOT EXISTS (SELECT 1 FROM github_history_hunk_keys k
      WHERE (k.evidence_id,k.change_index,k.hunk_index)=(p.evidence_id,p.change_index,p.hunk_index));
    INSERT INTO github_history_hunks_fts(rowid,path,before_text,after_text)
    SELECT k.id,p.path,p.before_text,p.after_text FROM github_history_hunk_projection p JOIN github_history_hunk_keys k
    USING(evidence_id,change_index,hunk_index) WHERE p.evidence_id=new.rowid
      AND NOT EXISTS (SELECT 1 FROM github_history_hunks_fts f WHERE f.rowid=k.id);
END;
