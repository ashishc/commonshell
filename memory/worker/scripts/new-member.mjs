// Create a member token. Prints the token (give it to the member, once) and
// the MEMBERS entry to add to the Worker secret. Usage:
//   node scripts/new-member.mjs <team-id> <user-id>
import { createHash, randomBytes } from "node:crypto";

const [team, user] = process.argv.slice(2);
const id = /^[a-z0-9_-]{1,64}$/;
if (!id.test(team ?? "") || !id.test(user ?? "")) {
  console.error("usage: node scripts/new-member.mjs <team-id> <user-id>   (ids: a-z 0-9 _ -)");
  process.exit(1);
}
const token = randomBytes(32).toString("base64url");
const hash = createHash("sha256").update(token).digest("hex");
console.log(`Token for ${user} (put in their .env as PF_MEMORY_TOKEN; shown once):\n  ${token}\n`);
console.log(`Add to the MEMBERS secret JSON:\n  "${hash}": {"team": "${team}", "user": "${user}"}`);
