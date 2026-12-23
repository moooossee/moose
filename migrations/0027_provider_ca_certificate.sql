ALTER TABLE providers ADD COLUMN ca_certificate BLOB
  CHECK (
    ca_certificate IS NULL OR (
      kind IN ('ollama', 'custom')
      AND is_managed = 0
      AND lower(substr(base_url, 1, 6)) = 'https:'
      AND typeof(ca_certificate) = 'blob'
      AND length(ca_certificate) BETWEEN 1 AND 65536
    )
  );

UPDATE providers
SET ca_certificate = ollama_ca_certificate
WHERE ollama_ca_certificate IS NOT NULL;

ALTER TABLE providers DROP COLUMN ollama_ca_certificate;
