import fs from "node:fs/promises";
import process from "node:process";

// node-cli with Node's modules by their default imports: `fs.readFile` is the catalog's
// `readFile` (Rule 6.8).
// A command-line build: the file system answers the read and takes the output, and the
// terminal takes what the command prints (Rule 6.8).
export async function build(file: string): Promise<number> {
  const source = await fs.readFile(file, "utf8");
  const output = compile(source);
  if (output.errors.length > 0) {
    process.stderr.write(`${output.errors.join("\n")}\n`);
    return 1;
  }
  await fs.writeFile(`${file}.js`, output.code, "utf8");
  process.stdout.write(`Compiled ${file}\n`);
  return 0;
}

function compile(source: string) {
  const code = source.trim();
  const errors: string[] = [];
  return { code, errors };
}
