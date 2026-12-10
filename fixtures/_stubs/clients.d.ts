declare module "openai" {
  export class OpenAI {
    responses: {
      create(args: { input: string }): Promise<{ output_text: string }>;
    };
  }
}
