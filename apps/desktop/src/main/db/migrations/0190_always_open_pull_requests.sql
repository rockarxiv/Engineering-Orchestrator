-- A repository no longer chooses whether EO opens a pull request for
-- its work (EO-2): the step that opens one always does. The setting is
-- taken off every repository that held it, on or off, so nothing stored
-- still reads as a choice somebody could make.
UPDATE `workspaces`
SET `config` = json_remove(`config`, '$.forgeOpenPr')
WHERE `kind` = 'git-worktree' AND json_type(`config`, '$.forgeOpenPr') IS NOT NULL;
