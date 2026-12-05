# node-efs-react: save receiver for the React viewer

`server.mjs` runs `createSaveHandler` from `@nitro-xml/node` (atomic write to `./saved`, 413/422 guards) and a
`/hook` route that verifies the HMAC-signed webhook. From the React app:

```jsx
<NitroViewer src={url} ref={ref} />
// on a Save button:
await fetch(`/save?name=${encodeURIComponent("book.xlsx")}`, { method: "POST", body: await ref.current.save() });
```

Run the server with `npm i @nitro-xml/node` (or workspace link) then `node server.mjs`. See `packages/nitro-xml-node/README.md`.
