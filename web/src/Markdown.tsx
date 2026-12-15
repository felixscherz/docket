import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";

/** Agent text as Markdown (GitHub flavour); links open in a new tab. Raw HTML is not rendered. */
export function Markdown({ text }: { text: string }) {
  return (
    <div className="md">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          a: ({ node: _n, ...props }) => <a {...props} target="_blank" rel="noreferrer" />,
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}
