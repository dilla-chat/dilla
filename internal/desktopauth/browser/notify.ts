// The two notification types desktop.ts names. This file was the retired web client's notifier;
// only these interfaces are left, because the sign-in page's bundle needs nothing else and the rest went with the web client.

export interface NotificationHandle { onaction?: ((action: 'answer' | 'decline') => void) | null; onclick: ((ev: Event) => unknown) | null; close(): void; }
export interface NotificationCtor { readonly permission: NotificationPermission; new (title: string, options: NotificationOptions): NotificationHandle; }
