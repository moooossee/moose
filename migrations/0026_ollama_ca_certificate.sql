ALTER TABLE providers ADD COLUMN ollama_ca_certificate BLOB
  CHECK (
    ollama_ca_certificate IS NULL OR (
      kind = 'ollama'
      AND is_managed = 0
      AND lower(substr(base_url, 1, 6)) = 'https:'
      AND typeof(ollama_ca_certificate) = 'blob'
      AND length(ollama_ca_certificate) BETWEEN 1 AND 65536
    )
  );
