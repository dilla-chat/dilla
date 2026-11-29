import type { Meta, StoryObj } from '@storybook/react-vite';
import { LinkBanner } from './LinkBanner.tsx';

// The theme toolbar uses the shared theme catalog. A real 390px phone width.
const meta = { title: 'Shell/LinkBanner', component: LinkBanner, parameters: { layout: 'fullscreen' } } satisfies Meta<typeof LinkBanner>;
export default meta;
type Story = StoryObj<typeof meta>;

const labels = { offline: 'offline · reconnecting to chat.example.org', connecting: 'connecting to chat.example.org' };
const frame = (el: React.ReactNode) => <div style={{ maxWidth: 390 }}>{el}</div>;

export const Offline: Story = { args: { status: 'offline', labels }, render: args => frame(<LinkBanner {...args} />) };
export const Connecting: Story = { args: { status: 'connecting', labels }, render: args => frame(<LinkBanner {...args} />) };
