CREATE TABLE offline_equipped_skins (
    minecraft_user_uuid TEXT NOT NULL PRIMARY KEY,
    texture_key TEXT NOT NULL,
    variant TEXT NOT NULL CHECK (variant IN ('CLASSIC', 'SLIM', 'UNKNOWN')),
    FOREIGN KEY (minecraft_user_uuid) REFERENCES minecraft_users(uuid)
        ON DELETE CASCADE ON UPDATE CASCADE
);
