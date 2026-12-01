# node-efs-react

`server.mjs` serves a directory (`NITRO_DOC_ROOT`, default `docs`; a stand-in for an EFS mount) through `createRangeHandler`. The Vite page reads `cells_100k.xlsx` with `HEAD` + 64 KiB `Range` requests and opens it in `<NitroViewer>`.

```
npm install && npm run test:e2e:install
npm run test:e2e   # starts server (:4580) and vite (:4581)
```
