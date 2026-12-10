# Skill: memory-schema-change

Use for any change to the learning-memory format, settings schema, or plugin API.

## Steps

1. RFC required — these are long-term contracts. No code before agreement.
2. Write a migration: old data must load and migrate without loss. Add a
   compat test: seed data from the previous version, assert it loads and
   migrates. Add a corrupt-data test: corrupt file must start with defaults +
   a visible warning, without deleting the corrupt file.
3. Bump the format version; document the change in `docs/architecture.md`.
4. Flag the PR as security/contract-sensitive; the maintainer tests it
   personally on a real device.
5. Run the full check set, including `cargo test` and the E2E suite.
