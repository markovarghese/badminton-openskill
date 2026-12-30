-- Milestone 2: Track active OpenSkillConfig SHA-256 hash so server startup
-- automatically recomputes ratings whenever production hyperparameters change.

IF COL_LENGTH(N'dbo.sync_state', N'openskill_config_hash') IS NULL
BEGIN
    ALTER TABLE dbo.sync_state
        ADD openskill_config_hash NVARCHAR(64) NULL;
END;
