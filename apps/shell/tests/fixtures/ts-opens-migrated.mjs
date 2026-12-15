// The rollback of rust/W8.md's B1, run by apps/shell/tests/ported/migrations.rs under tsx: a
// database the core migrated, opened by the TypeScript backend as `startMain` opens it, with
// what it found said on one line. Nothing of the core's is read here.
//
//   tsx ts-opens-migrated.mjs <apps/desktop> <database>
const [desktop, database] = process.argv.slice(2);
const { openDb } = await import(`${desktop}/src/main/db/client.ts`);
const migrate = await import(`${desktop}/src/main/db/migrate.ts`);
const handle = openDb(database);
try {
  const isNew = migrate.isNewDatabase(handle.db);
  let error = null;
  try {
    migrate.runMigrations(handle.db, `${desktop}/src/main/db/migrations`);
  } catch (thrown) {
    error = String(thrown);
  }
  console.log(JSON.stringify({ isNew, error, version: migrate.getSchemaVersion(handle.db) }));
} finally {
  handle.close();
}
