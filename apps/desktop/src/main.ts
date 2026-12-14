import { setLanguage } from './lib/i18n.svelte';
import { mount } from 'svelte';
import App from './App.svelte';
import { applyAppearance, loadPreferences } from './lib/preferences';
import './theme.css';

const preferences = loadPreferences();
setLanguage(preferences.language);
applyAppearance(preferences);
mount(App, { target: document.getElementById('app')! });
