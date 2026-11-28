import type { Meta, StoryObj } from '@storybook/react-vite';
import { OnboardingFrame } from './OnboardingFrame.tsx';
import { TextField } from '../TextField/TextField.tsx';
import { Banner } from '../Banner/Banner.tsx';
import { Button } from '../Button/Button.tsx';

// Every string is L-COPY-01's, with {instance} = chat.example.org.
const connect = (
  <>
    <p>You need an invite from someone on chat.example.org. Paste it below.</p>
    <TextField id="invite" label="Invite" value="k7qm3zrdw0pahv5cj8zem4tbs6" onChange={() => {}} hint="A code or a link, as you received it." />
  </>
);
const meta = {
  title: 'Ceremony/OnboardingFrame', component: OnboardingFrame,
  args: { title: 'Join chat.example.org', stepLabel: 'Step 1 of 5', children: connect, footer: <Button variant="accent" type="submit">Continue</Button> },
} satisfies Meta<typeof OnboardingFrame>;
export default meta;
type Story = StoryObj<typeof meta>;
export const Step: Story = {};
export const WithError: Story = {
  args: {
    title: 'What this browser keeps', stepLabel: 'Step 4 of 5',
    children: (
      <>
        <Banner tone="danger" action={{ label: 'Reload', onAction: () => {} }}>The connection dropped while creating your account. Reload the page to finish.</Banner>
        <p>This browser now holds the key of this device, in its storage for chat.example.org. The key never leaves this browser.</p>
        <p>Clearing this site’s data removes the key and the messages kept here, and this browser stops being your device.</p>
        <p>To use this account in another browser, sign in there with your password, this recovery key and the second factor you add next. Messages sent before that browser joins are not shown in it.</p>
        <p>A private window forgets all of this when it closes.</p>
      </>
    ),
    footer: <><Button>Back</Button><Button variant="accent" type="submit">Create account</Button></>,
  },
};
export const Narrow: Story = { decorators: [Story => <div style={{ width: 360 }}><Story /></div>] };
