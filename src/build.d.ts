declare const __WEB_PWA__: boolean;
declare const __APP_RELEASE__: string;

declare module 'libheif-js/libheif-wasm/libheif.js' {
  const factory: (options?: Record<string, unknown>) => unknown;
  export default factory;
}
