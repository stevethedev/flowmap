import { readFile, writeFile } from "node:fs/promises";
import { stderr, stdout } from "node:process";

// A command-line build: the file system answers the read and takes the output, and the
// terminal takes what the command prints (Rule 6.8).
export async function build(file: string): Promise<number> {
  const source = await readFile(file, "utf8");
  const output = compile(source);
  if (output.errors.length > 0) {
    stderr.write(`${output.errors.join("\n")}\n`);
    return 1;
  }
  await writeFile(`${file}.js`, output.code, "utf8");
  stdout.write(`Compiled ${file}\n`);
  return 0;
}

function compile(source: string) {
  const code = source.trim();
  const errors: string[] = [];
  return { code, errors };
}
